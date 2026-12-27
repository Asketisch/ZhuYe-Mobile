//! 远程终端视图：连上 `/v1/ws/pty`，把输出喂给 VT 解析器并画成等宽网格；
//! 按键与命令由底部的输入栏发出（见 [`input_bar`]），画面拼装见 [`term_screen`]。
//!
//! 终端会话不可恢复：流断开后不自动重连，由用户点「重新连接」再开一个。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Context, Entity, EventEmitter, ScrollEvent, Subscription, Task, Window, prelude::*};
use gpui_kit::component::input::{InputEvent, InputState};
use zhuye_mobile_core::protocol::StatusInfo;
use zhuye_mobile_core::ws::{PtyEvent, PtySender, PtyStream};

use super::input_bar::Key;
use super::vt::{Size, Vt};
use crate::platform;
use crate::state::{AppState, Nav, ToastLevel, spawn_io};
use crate::theme::{
    TERM_FONT_DEFAULT_DESKTOP, TERM_FONT_DEFAULT_MOBILE, TERM_FONT_MAX, TERM_FONT_MIN,
};

/// 连接建立前的初始行列数；第一帧布局后立刻按实际区域调整。
const INITIAL_SIZE: Size = Size { cols: 80, rows: 24 };

/// 与桌面端终端流的连接状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Link {
    Connecting,
    Open,
    Closed(String),
}

pub struct TerminalView {
    pub(super) app: Entity<AppState>,
    peer_id: String,
    workspace: String,
    /// VT 解析器 + 网格。绘制回调在元素布局阶段读取，所以用 `Rc<RefCell>` 而不是实体字段借用。
    pub(super) vt: Rc<RefCell<Vt>>,
    /// 终端流的发送端；布局阶段调整行列时也要用它通知桌面端。
    pub(super) sender: Rc<RefCell<Option<PtySender>>>,
    pub(super) link: Link,
    pub(super) font_size: f32,
    pub(super) metrics: super::term_render::Metrics,
    pub(super) input: Entity<InputState>,
    /// 连接代际号：重连时递增，防止旧连接的 `Closed`/`Error` 误杀新会话。
    conn_gen: u64,
    /// 当前事件接收任务；重连替换或销毁视图时自动取消。
    _event_task: Option<Task<()>>,
    /// 亚行滚动像素累加器，保证慢速触摸/触控板滚动也能累计触发翻行。
    scroll_accum_y: f32,
    last_alt_screen: bool,
    _subscriptions: Vec<Subscription>,
}

impl TerminalView {
    pub fn new(
        app: Entity<AppState>,
        peer_id: &str,
        workspace: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let state = InputState::new(window, cx).placeholder("输入命令回车执行…");
            state.focus(window, cx);
            state
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, ev, window, cx| {
            this.on_input_event(ev, window, cx)
        });
        let font_size = if platform::IS_MOBILE {
            TERM_FONT_DEFAULT_MOBILE
        } else {
            TERM_FONT_DEFAULT_DESKTOP
        };
        let mut this = Self {
            app,
            peer_id: peer_id.to_owned(),
            workspace: workspace.to_owned(),
            vt: Rc::new(RefCell::new(Vt::new(INITIAL_SIZE))),
            sender: Rc::new(RefCell::new(None)),
            link: Link::Connecting,
            font_size,
            metrics: super::term_render::Metrics::measure(cx, font_size),
            input,
            conn_gen: 0,
            _event_task: None,
            scroll_accum_y: 0.0,
            last_alt_screen: false,
            _subscriptions: vec![subscription],
        };
        this.connect(false, cx);
        this
    }

    pub(super) fn is_open(&self) -> bool {
        self.link == Link::Open
    }

    pub(super) fn workspace_label(&self) -> &str {
        workspace_label_of(&self.workspace)
    }

    /// 实时缩放终端字号并触发重新测量与 PTY resize。
    pub(super) fn zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = (self.font_size + delta).clamp(TERM_FONT_MIN, TERM_FONT_MAX);
        if (next - self.font_size).abs() < 0.01 {
            return;
        }
        self.font_size = next;
        self.metrics = super::term_render::Metrics::measure(cx, next);
        cx.notify();
    }

    pub(super) fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.vt.borrow_mut().scroll_to_bottom();
        self.scroll_accum_y = 0.0;
        cx.notify();
    }

    pub(super) fn focus_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.focus(window, cx));
        platform::show_keyboard();
    }

    /// 开一条新的终端流（首次进入先确认 `/status`，断线后重连时重新探测权限）。
    fn connect(&mut self, force_status: bool, cx: &mut Context<Self>) {
        let client = match self.app.read(cx).client(&self.peer_id) {
            Ok(client) => Arc::new(client),
            Err(e) => {
                self.close(Link::Closed(e.to_string()));
                cx.notify();
                return;
            }
        };
        self.conn_gen = self.conn_gen.wrapping_add(1);
        let generation = self.conn_gen;
        self.link = Link::Connecting;
        let cached = self.app.read(cx).status(&self.peer_id).cloned();
        if force_status || cached.is_none() {
            let peer_id = self.peer_id.clone();
            let runtime = self.app.read(cx).runtime.clone();
            let status_client = client.clone();
            spawn_io(
                cx,
                &runtime,
                async move { status_client.status().await },
                move |this, result, cx| {
                    if this.conn_gen != generation {
                        return;
                    }
                    match result {
                        Ok(status) => {
                            this.app.update(cx, |app, cx| {
                                app.note_status(&peer_id, status.clone(), cx)
                            });
                            this.connect_with_status(generation, client, &status, cx);
                        }
                        Err(e) => {
                            let safe = sanitize_term_notice(&e.to_string());
                            this.vt.borrow_mut().feed(&format!("\r\n[错误] {safe}\r\n"));
                            this.close(Link::Closed(e.to_string()));
                            cx.notify();
                        }
                    }
                },
            );
            cx.notify();
            return;
        }
        if let Some(status) = cached {
            self.connect_with_status(generation, client, &status, cx);
        }
    }

    fn connect_with_status(
        &mut self,
        generation: u64,
        client: Arc<zhuye_mobile_core::PeerClient>,
        status: &StatusInfo,
        cx: &mut Context<Self>,
    ) {
        if !status.share_workspaces || !status.allow_remote_write {
            let msg = if !status.share_workspaces {
                "桌面端已关闭工作区共享，无法打开远程终端"
            } else {
                "桌面端未开启远程终端（需同时启用工作区共享与远程写入）"
            };
            let safe = sanitize_term_notice(msg);
            self.vt.borrow_mut().feed(&format!("\r\n[提示] {safe}\r\n"));
            self.close(Link::Closed(msg.into()));
            cx.notify();
            return;
        }
        // 使用当前 VT 尺寸（重连时已是手机适配后的行列数，而非固定 80×24）。
        let size = self.vt.borrow().size();
        let runtime = self.app.read(cx).runtime.clone();
        let stream = PtyStream::connect(
            &runtime,
            client,
            &self.workspace,
            size.cols as u16,
            size.rows as u16,
        );
        let (sender, mut events) = stream.into_parts();
        *self.sender.borrow_mut() = Some(sender);
        self._event_task = Some(cx.spawn(async move |this, cx| {
            while let Some(ev) = events.recv().await {
                let keep = this.update(cx, |view, cx| {
                    if view.conn_gen != generation {
                        return false;
                    }
                    view.on_event(ev, cx);
                    true
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn on_event(&mut self, ev: PtyEvent, cx: &mut Context<Self>) {
        // 退出、出错或已断开后流任务都会收尾，这里只在尚未结束时补一句说明。
        let already_ended = matches!(self.link, Link::Closed(_));
        match ev {
            PtyEvent::Opened => {
                if !already_ended {
                    self.link = Link::Open;
                }
            }
            PtyEvent::Output(text) => {
                if !already_ended {
                    self.link = Link::Open;
                    self.vt.borrow_mut().feed(&text);
                }
            }
            PtyEvent::Exit { code } => {
                self.vt
                    .borrow_mut()
                    .feed(&format!("\r\n[进程已退出 code={}]\r\n", code.unwrap_or(0)));
                self.close(Link::Closed("已退出".into()));
            }
            PtyEvent::Error(msg) => {
                let safe = sanitize_term_notice(&msg);
                self.vt.borrow_mut().feed(&format!("\r\n[错误] {safe}\r\n"));
                self.close(Link::Closed("出错了".into()));
            }
            PtyEvent::Closed => {
                if !already_ended {
                    self.vt.borrow_mut().feed("\r\n[连接已断开]\r\n");
                    self.close(Link::Closed("已断开".into()));
                }
            }
        }
        cx.notify();
    }

    fn close(&mut self, link: Link) {
        self.link = link;
        *self.sender.borrow_mut() = None;
    }

    fn on_input_event(&mut self, ev: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            InputEvent::PressEnter { .. } => self.send_line(window, cx),
            InputEvent::Focus => platform::show_keyboard(),
            InputEvent::Blur => platform::hide_keyboard(),
            InputEvent::Change => cx.notify(),
        }
    }

    /// 把输入栏的一行加上回车发给桌面端的 shell，然后清空输入栏；空输入直接发送裸回车。
    pub(super) fn send_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let mut bytes = text.into_bytes();
        bytes.push(b'\r');
        if self.send_raw(&bytes, cx) {
            self.input
                .update(cx, |state, cx| state.set_value("", window, cx));
            cx.notify();
        }
    }

    /// 直接发送原始字节（控制键、方向键）。返回是否成功送达。
    fn send_raw(&mut self, bytes: &[u8], cx: &mut Context<Self>) -> bool {
        let sent = self
            .sender
            .borrow()
            .as_ref()
            .map(|sender| sender.input(bytes.to_vec()));
        let outcome = match sent {
            Some(Ok(())) => None,
            Some(Err(e)) => Some(e.to_string()),
            // 流还没连上时命令直接丢弃，与 PWA 的行为一致；只有明确的失败才提示。
            None => return false,
        };
        self.vt.borrow_mut().scroll_to_bottom();
        match outcome {
            None => true,
            Some(message) => {
                self.app.update(cx, |app, cx| {
                    app.toast(ToastLevel::Error, format!("发送失败：{message}"), cx)
                });
                false
            }
        }
    }

    /// 滚轮 / 触摸滚动：普通屏幕翻回滚缓冲；全屏应用里换成方向键交给应用自己处理。
    /// GPUI 约定 `delta.y > 0` 表示内容下移（看更早的历史），与 `alacritty_terminal` 正值上翻同号。
    pub(super) fn on_scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let alt_screen = self.vt.borrow().alt_screen();
        if alt_screen != self.last_alt_screen {
            self.last_alt_screen = alt_screen;
            self.scroll_accum_y = 0.0;
        }
        let delta = ev.delta.pixel_delta(self.metrics.line_h);
        let line_h = f32::from(self.metrics.line_h).max(1.0);
        self.scroll_accum_y += f32::from(delta.y);
        let lines = (self.scroll_accum_y / line_h).trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_accum_y -= lines as f32 * line_h;
        if alt_screen {
            let dir = if lines > 0 {
                super::input_bar::ArrowDir::Up
            } else {
                super::input_bar::ArrowDir::Down
            };
            let key = dir.sequence(self.vt.borrow().app_cursor());
            // 一次手势最多翻 6 行，避免惯性滚动把应用刷过头。
            for _ in 0..lines.unsigned_abs().min(6) {
                if !self.send_raw(key, cx) {
                    break;
                }
            }
        } else {
            self.vt.borrow_mut().scroll(lines);
        }
        cx.notify();
    }

    /// 发一个快捷键；方向键按当前光标模式选序列。
    pub(super) fn send_key(&mut self, key: Key, cx: &mut Context<Self>) {
        let bytes = match key {
            Key::Clear => {
                self.vt.borrow_mut().clear_screen();
                cx.notify();
                return;
            }
            Key::CopyScreen => {
                let text = self.vt.borrow().visible_text();
                let result = platform::clipboard_write(&text);
                self.app.update(cx, |app, cx| match result {
                    Ok(()) => app.toast(crate::state::ToastLevel::Success, "已复制可见区域", cx),
                    Err(e) => app.toast(crate::state::ToastLevel::Error, e, cx),
                });
                cx.notify();
                return;
            }
            Key::Raw(bytes) => bytes.to_vec(),
            Key::Arrow(dir) => dir.sequence(self.vt.borrow().app_cursor()).to_vec(),
        };
        self.send_raw(&bytes, cx);
        cx.notify();
    }

    pub(super) fn reconnect(&mut self, cx: &mut Context<Self>) {
        self.vt.borrow_mut().reset();
        self.scroll_accum_y = 0.0;
        self.last_alt_screen = false;
        self.connect(true, cx);
    }
}

impl EventEmitter<Nav> for TerminalView {}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        super::term_screen::render(self, cx)
    }
}

/// 从 POSIX 或 Windows 风格工作区路径中提取末尾目录名。
fn workspace_label_of(workspace: &str) -> &str {
    workspace
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("终端")
}

/// 过滤写入 VT 网格的本地错误/提示文案中的控制字符（含 C0 / ESC / DEL / C1），防止转义注入。
fn sanitize_term_notice(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\r' | '\n' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
#[path = "term_view_tests.rs"]
mod tests;
