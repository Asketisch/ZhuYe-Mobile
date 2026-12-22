//! 远程终端视图：连上 `/v1/ws/pty`，把输出喂给 VT 解析器并画成等宽网格；
//! 按键与命令由底部的输入栏发出（见 [`input_bar`]），画面拼装见 [`term_screen`]。
//!
//! 终端会话不可恢复：流断开后不自动重连，由用户点「重新连接」再开一个。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Context, Entity, EventEmitter, ScrollEvent, Subscription, Window, prelude::*};
use gpui_kit::component::input::{InputEvent, InputState};
use zhuye_mobile_core::ws::{PtyEvent, PtySender, PtyStream};

use super::input_bar::Key;
use super::vt::{Size, Vt};
use crate::platform;
use crate::state::{AppState, Nav, ToastLevel};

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
    pub(super) metrics: super::term_render::Metrics,
    pub(super) input: Entity<InputState>,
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
        let mut this = Self {
            app,
            peer_id: peer_id.to_owned(),
            workspace: workspace.to_owned(),
            vt: Rc::new(RefCell::new(Vt::new(INITIAL_SIZE))),
            sender: Rc::new(RefCell::new(None)),
            link: Link::Connecting,
            metrics: super::term_render::Metrics::measure(cx),
            input,
            _subscriptions: vec![subscription],
        };
        this.connect(cx);
        this
    }

    pub(super) fn is_open(&self) -> bool {
        self.link == Link::Open
    }

    /// 开一条新的终端流（首次进入与断线后重连都走这里）。
    fn connect(&mut self, cx: &mut Context<Self>) {
        let client = match self.app.read(cx).client(&self.peer_id) {
            Ok(client) => Arc::new(client),
            Err(e) => {
                self.link = Link::Closed(e.to_string());
                return;
            }
        };
        self.link = Link::Connecting;
        let runtime = self.app.read(cx).runtime.clone();
        let stream = PtyStream::connect(
            &runtime,
            client,
            &self.workspace,
            INITIAL_SIZE.cols as u16,
            INITIAL_SIZE.rows as u16,
        );
        let (sender, mut events) = stream.into_parts();
        *self.sender.borrow_mut() = Some(sender);
        cx.spawn(async move |this, cx| {
            while let Some(ev) = events.recv().await {
                if this.update(cx, |view, cx| view.on_event(ev, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn on_event(&mut self, ev: PtyEvent, cx: &mut Context<Self>) {
        // 退出与出错后流任务也会收尾，这里只在没有别的原因时补一句说明。
        let already_ended =
            matches!(self.link, Link::Closed(_)) && self.link != Link::Closed("已断开".into());
        match ev {
            PtyEvent::Output(text) => {
                self.link = Link::Open;
                self.vt.borrow_mut().feed(&text);
            }
            PtyEvent::Exit { code } => {
                self.vt
                    .borrow_mut()
                    .feed(&format!("\r\n[进程已退出 code={}]\r\n", code.unwrap_or(0)));
                self.close(Link::Closed("已退出".into()));
            }
            PtyEvent::Error(msg) => {
                self.vt.borrow_mut().feed(&format!("\r\n[错误] {msg}\r\n"));
                self.close(Link::Closed("出错了".into()));
            }
            PtyEvent::Closed => {
                if !already_ended {
                    self.vt.borrow_mut().feed("\r\n[连接已断开]\r\n");
                }
                self.close(Link::Closed("已断开".into()));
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

    /// 把输入栏的一行加上回车发给桌面端的 shell，然后清空输入栏。
    pub(super) fn send_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim_end().to_owned();
        if text.is_empty() {
            return;
        }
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
    pub(super) fn on_scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let delta = ev.delta.pixel_delta(self.metrics.line_h);
        let lines = (-delta.y / self.metrics.line_h).round() as i32;
        if lines == 0 {
            return;
        }
        let alt_screen = self.vt.borrow().alt_screen();
        if alt_screen {
            let key = match (self.vt.borrow().app_cursor(), lines > 0) {
                (true, true) => &b"\x1bOA"[..],
                (true, false) => &b"\x1bOB"[..],
                (false, true) => &b"\x1b[A"[..],
                (false, false) => &b"\x1b[B"[..],
            };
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
            Key::Arrow(seq) => {
                // `CSI A` → `SS3 A`：应用光标模式下方向键用 `\x1bO` 前缀。
                if self.vt.borrow().app_cursor() {
                    vec![0x1b, b'O', seq[2]]
                } else {
                    seq.to_vec()
                }
            }
        };
        self.send_raw(&bytes, cx);
        cx.notify();
    }

    pub(super) fn reconnect(&mut self, cx: &mut Context<Self>) {
        self.vt.borrow_mut().clear_screen();
        self.connect(cx);
    }
}

impl EventEmitter<Nav> for TerminalView {}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        super::term_screen::render(self, cx)
    }
}
