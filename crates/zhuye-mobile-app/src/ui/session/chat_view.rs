//! 聊天视图的状态与事件流：快照 + 实时事件 → [`ChatModel`]，经虚拟列表展示。
//!
//! 打开会话时先拉快照（历史 / 台前后台会话），再连接会话流；断线由流任务自动重连，
//! 重连成功后重拉快照补齐断线期间遗漏的事件。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{
    AnyElement, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, prelude::*,
};
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use zhuye_mobile_core::{
    MobileError, PeerClient, ops,
    reducer::{ChatModel, SnapshotSync},
    ws::SessionSubmitter,
};
use zhuye_protocol::Submission;

use crate::platform;
use crate::state::{AppState, ChatTarget};
use crate::ui::{permission_mode_label, pill};

/// 与桌面端会话流的连接状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Link {
    Connecting,
    Open,
    /// 断线后按指数退避重连中；携带断开原因。
    Reconnecting(String),
    /// 桌面端在打开阶段拒绝（会话不存在、共享已关闭等），不再重连。
    Failed(String),
    /// 远端只读会话：只展示快照，不连接会话流。
    ReadOnly,
}

/// 结构化选择题里一道题的作答。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Selection {
    pub chosen: Vec<usize>,
}

/// 挂起卡片输入框订阅的强类型键，避免 `request_id` 含 `:` 时前缀匹配误删其他卡片的订阅。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum InputSubKey {
    Ask(String),
    Deny(String),
    QuestionCustom(String, usize),
}

impl InputSubKey {
    pub(super) fn request_id(&self) -> &str {
        match self {
            Self::Ask(id) | Self::Deny(id) | Self::QuestionCustom(id, _) => id.as_str(),
        }
    }
}

pub struct ChatView {
    pub(super) app: Entity<AppState>,
    pub(super) peer_id: String,
    pub(super) target: ChatTarget,
    pub(super) model: ChatModel,
    pub(super) scroller: Entity<MessageScrollerState>,
    pub(super) composer: Entity<TextareaState>,
    pub(super) link: Link,
    pub(super) writable: bool,
    /// 是否已拿到桌面端 `/status`；未知时按只读处理并自动拉取。
    pub(super) status_known: bool,
    /// 桌面端是否开启移动端端点：关闭时没有快照可用，只能靠事件流增量构建。
    pub(super) mobile_web: bool,
    /// 展开的思考块 / 工具调用，按行下标。
    pub(super) expanded: HashSet<usize>,
    /// 已回执、等待桌面端 `interaction_resolved` 确认的请求。
    pub(super) responded: HashSet<String>,
    /// 选择题的作答状态，按请求 id。
    pub(super) selections: HashMap<String, Vec<Selection>>,
    /// 自由文本询问的输入框，按请求 id。
    pub(super) ask_inputs: HashMap<String, Entity<InputState>>,
    /// 选择题每题的「自定义补充」输入框，键为 `(请求 id, 题号)`。
    pub(super) custom_inputs: HashMap<(String, usize), Entity<InputState>>,
    /// 审批拒绝原因输入框，按请求 id；留空时用默认原因。
    pub(super) deny_inputs: HashMap<String, Entity<InputState>>,
    /// 各挂起输入框的事件订阅，随对应输入框一同释放。
    pub(super) input_subs: HashMap<InputSubKey, Subscription>,
    /// Markdown 渲染缓存：保持 `SharedString` 指针稳定以命中 `TextView` 的指针相等缓存。
    pub(super) md_cache: HashMap<String, SharedString>,
    /// 重命名对话框输入框订阅（每次弹窗替换）。
    pub(super) dialog_sub: Option<Subscription>,
    pub(super) client: Option<Arc<PeerClient>>,
    pub(super) submitter: Option<SessionSubmitter>,
    /// 是否成功连上过：用于区分首次连接与重连。
    pub(super) ever_opened: bool,
    /// 快照请求代际号与缓冲同步器：防过期快照覆盖更新的 WS 事件或丢掉历史。
    pub(super) snapshot_seq: u64,
    pub(super) sync: SnapshotSync,
    pub(super) snapshot_loading: bool,
    /// 是否已至少成功加载过一次快照；用于区分「历史未加载」与「后续静默刷新失败」。
    pub(super) snapshot_loaded: bool,
    /// 首开快照失败原因，供空态与顶部警告条持久展示并允许重试（N2）。
    pub(super) snapshot_error: Option<String>,
    /// 最近一次因事件流落后自动重拉快照的时间（用于 2 秒节流防风暴）。
    pub(super) last_lag_reload: Option<std::time::Instant>,
    /// 会话流代际号：重新打开连接时递增，忽略旧任务事件。
    pub(super) stream_gen: u64,
    _subscriptions: Vec<Subscription>,
}

impl ChatView {
    pub fn new(
        app: Entity<AppState>,
        peer_id: &str,
        target: ChatTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .placeholder("输入消息…")
                .autocorrect(true);
            // 桌面：回车发送、Shift+回车换行（与 PWA 一致）；
            // 手机软键盘没有 Shift，回车换行，用发送按钮发送。
            if !platform::IS_MOBILE {
                state.set_submit_on_enter(true, cx);
            }
            state
        });
        let subscription = cx.subscribe_in(&composer, window, |this, _, ev, window, cx| {
            this.on_composer_event(ev, window, cx)
        });
        let observe_app = cx.observe(&app, |this, app, cx| this.sync_capabilities(&app, cx));
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx));
        let (writable, status_known, mobile_web) = {
            let app = app.read(cx);
            (
                app.can_write(peer_id) && !target.readonly(),
                app.status_known(peer_id),
                app.mobile_web_enabled(peer_id),
            )
        };
        let mut this = Self {
            app,
            peer_id: peer_id.to_owned(),
            target,
            model: ChatModel::new(),
            scroller,
            composer,
            link: Link::Connecting,
            writable,
            status_known,
            mobile_web,
            expanded: HashSet::new(),
            responded: HashSet::new(),
            selections: HashMap::new(),
            ask_inputs: HashMap::new(),
            custom_inputs: HashMap::new(),
            deny_inputs: HashMap::new(),
            input_subs: HashMap::new(),
            md_cache: HashMap::new(),
            dialog_sub: None,
            client: None,
            submitter: None,
            ever_opened: false,
            snapshot_seq: 0,
            sync: SnapshotSync::new(),
            snapshot_loading: false,
            snapshot_loaded: false,
            snapshot_error: None,
            last_lag_reload: None,
            stream_gen: 0,
            _subscriptions: vec![subscription, observe_app],
        };
        this.open(cx);
        this
    }

    pub(super) fn cached_markdown(&mut self, key: String, text: &str) -> SharedString {
        if let Some(existing) = self.md_cache.get(&key)
            && existing.as_ref() == text
        {
            return existing.clone();
        }
        let shared = SharedString::from(text.to_owned());
        self.md_cache.insert(key, shared.clone());
        shared
    }

    /// 把模型的变化同步给虚拟列表：新增的行 `append`，就地改写的行重新测量高度。
    pub(super) fn sync_rows(&mut self, before: usize, cx: &mut Context<Self>) {
        let after = self.model.items.len();
        let touched = self.model.drain_touched();
        self.scroller.update(cx, |scroller, cx| {
            if after > before {
                scroller.append(after - before, cx);
            }
            for ix in touched {
                scroller.remeasure_items(ix..ix + 1, cx);
            }
        });
        cx.notify();
    }

    /// 发送一条提交；失败时提示并返回 false。
    pub(super) fn send(&mut self, sub: Submission, cx: &mut Context<Self>) -> bool {
        if !self.writable {
            return false;
        }
        let result = match &self.submitter {
            Some(submitter) => submitter.submit(sub),
            None => Err(MobileError::Stream("会话流未连接".into())),
        };
        match result {
            Ok(()) => true,
            Err(e) => {
                self.show_error(&e, cx);
                false
            }
        }
    }

    /// 回复一条挂起交互；发出后先在本地标记为「已回复」，等桌面端确认后卡片消失。
    pub(super) fn respond(&mut self, request_id: &str, sub: Submission, cx: &mut Context<Self>) {
        if self.send(sub, cx) {
            self.responded.insert(request_id.to_owned());
        }
        cx.notify();
    }

    pub(super) fn interrupt(&mut self, cx: &mut Context<Self>) {
        self.send(ops::interrupt(), cx);
    }

    pub(super) fn compact(&mut self, cx: &mut Context<Self>) {
        if self.send(ops::compact(None), cx) {
            self.app.update(cx, |app, cx| {
                app.toast(crate::state::ToastLevel::Info, "已请求压缩上下文", cx)
            });
        }
    }

    pub(super) fn rename(&mut self, title: String, cx: &mut Context<Self>) {
        self.send(ops::rename_session(title), cx);
    }

    /// 权限模式循环：自动 → 询问 → 计划（与 PWA 一致）。
    pub(super) fn cycle_permission_mode(&mut self, cx: &mut Context<Self>) {
        let next = ops::next_permission_mode(&self.model.permission_mode);
        self.send(ops::set_permission_mode(next), cx);
    }

    pub(super) fn toggle_expanded(&mut self, ix: usize, cx: &mut Context<Self>) {
        if !self.expanded.remove(&ix) {
            self.expanded.insert(ix);
        }
        self.scroller.update(cx, |scroller, cx| {
            scroller.remeasure_items(ix..ix + 1, cx);
        });
        cx.notify();
    }

    pub(super) fn show_error(&mut self, e: &MobileError, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| app.toast_error(e, cx));
    }

    pub(super) fn header_title(&self) -> String {
        self.model
            .title
            .clone()
            .or_else(|| self.target.title().map(str::to_owned))
            .unwrap_or_else(|| match &self.target {
                ChatTarget::New { .. } => "新建会话".to_string(),
                _ => "会话".to_string(),
            })
    }
}

impl EventEmitter<crate::state::Nav> for ChatView {}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::theme::palette();
        let this = cx.entity();
        let scroller = self.scroller.clone();
        // 行渲染回调在列表布局阶段才执行，那时视图实体未被借用，可以安全地 `update`。
        let list = MessageScroller::new("chat-scroller", scroller, move |ix, window, cx| {
            this.update(cx, |view, cx| view.render_row(ix, window, cx))
        })
        .flex_1()
        .min_h_0();
        let content: AnyElement = if self.model.items.is_empty() {
            if self.snapshot_loading {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::ui::empty_hint("正在加载会话…", cx))
                    .into_any_element()
            } else if let Some(err) = self.snapshot_error.clone() {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .px_6()
                    .child(crate::ui::error_box(format!("历史未加载：{err}"), cx))
                    .child(
                        Button::new("chat-retry-snapshot")
                            .primary()
                            .small()
                            .label("重试加载")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(true, cx))),
                    )
                    .into_any_element()
            } else {
                let text = if matches!(self.target, ChatTarget::New { .. }) {
                    "发送第一条消息开始新会话"
                } else {
                    "暂无消息"
                };
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::ui::empty_hint(text, cx))
                    .into_any_element()
            }
        } else {
            list.into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .child(self.render_header(cx))
            .child(content)
            .children(self.render_pending(window, cx))
            .child(self.render_actions(cx))
            .child(self.render_composer(cx))
    }
}

/// 顶栏连接状态圆点色与异常态短标签（正常连接仅显示绿点，减少视觉噪点）。
pub(super) fn link_status(link: &Link) -> (gpui::Hsla, Option<&'static str>) {
    let p = crate::theme::palette();
    match link {
        Link::Connecting => (p.info, Some("连接中")),
        Link::Open => (p.ok, None),
        Link::Reconnecting(_) => (p.warn, Some("重连中")),
        Link::Failed(_) => (p.danger, Some("已断开")),
        Link::ReadOnly => (p.warn, Some("只读")),
    }
}

/// 紧凑权限模式标签（去掉冗余「模式：」前缀）。
pub(super) fn mode_pill(mode: &str) -> AnyElement {
    let p = crate::theme::palette();
    pill(permission_mode_label(mode), p.fg_3)
}
