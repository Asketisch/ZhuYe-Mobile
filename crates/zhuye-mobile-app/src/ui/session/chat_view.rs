//! 聊天视图的状态与事件流：快照 + 实时事件 → [`ChatModel`]，经虚拟列表展示。
//!
//! 打开会话时先拉快照（历史 / 台前后台会话），再连接会话流；断线由流任务自动重连，
//! 重连成功后重拉快照补齐断线期间遗漏的事件。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{AnyElement, Context, Entity, EventEmitter, Subscription, Window, div, prelude::*};
use gpui_kit::component::{
    ActiveTheme,
    input::{InputState, TextareaState},
    message_scroller::{MessageScroller, MessageScrollerState},
};
use zhuye_mobile_core::{
    MobileError, PeerClient, ops,
    protocol::SessionSnapshot,
    reducer::ChatModel,
    ws::{SessionEvents, SessionStream, SessionSubmitter, StreamEvent},
};
use zhuye_protocol::{Event, EventMsg, Submission};

use crate::platform;
use crate::state::{AppState, ChatTarget, spawn_io};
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

pub struct ChatView {
    pub(super) app: Entity<AppState>,
    pub(super) peer_id: String,
    pub(super) target: ChatTarget,
    pub(super) model: ChatModel,
    pub(super) scroller: Entity<MessageScrollerState>,
    pub(super) composer: Entity<TextareaState>,
    pub(super) link: Link,
    pub(super) writable: bool,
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
    /// 选择题每题的「自定义补充」输入框，键为 `请求 id:题号`。
    pub(super) custom_inputs: HashMap<String, Entity<InputState>>,
    /// 审批拒绝原因输入框，按请求 id；留空时用默认原因。
    pub(super) deny_inputs: HashMap<String, Entity<InputState>>,
    client: Option<Arc<PeerClient>>,
    pub(super) submitter: Option<SessionSubmitter>,
    /// 是否成功连上过：用于区分首次连接与重连。
    ever_opened: bool,
    pub(super) subscriptions: Vec<Subscription>,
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
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx));
        let (writable, mobile_web) = {
            let app = app.read(cx);
            (
                app.can_write(peer_id) && !target.readonly(),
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
            mobile_web,
            expanded: HashSet::new(),
            responded: HashSet::new(),
            selections: HashMap::new(),
            ask_inputs: HashMap::new(),
            custom_inputs: HashMap::new(),
            deny_inputs: HashMap::new(),
            client: None,
            submitter: None,
            ever_opened: false,
            subscriptions: vec![subscription],
        };
        this.open(cx);
        this
    }

    /// 建立客户端、拉快照（有会话 id 时）并连接会话流。
    fn open(&mut self, cx: &mut Context<Self>) {
        let runtime = self.app.read(cx).runtime.clone();
        let client = match self.app.read(cx).client(&self.peer_id) {
            Ok(client) => Arc::new(client),
            Err(e) => {
                self.link = Link::Failed(e.to_string());
                return;
            }
        };
        self.client = Some(client.clone());
        if self.target.session_id().is_some() && self.mobile_web {
            self.load_snapshot(cx);
        }
        // 与 PWA 一致：桌面端正在查看另一台远端主机时只展示快照，不挂会话流。
        if self.target.readonly() {
            self.link = Link::ReadOnly;
            return;
        }
        let stream = SessionStream::connect(&runtime, client, self.target.to_session_target());
        let (submitter, events) = stream.into_parts();
        self.submitter = Some(submitter);
        self.pump(events, cx);
    }

    /// 独占事件接收端，把每条事件交给视图处理；视图销毁后任务结束。
    fn pump(&mut self, mut events: SessionEvents, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            while let Some(ev) = events.recv().await {
                if this
                    .update(cx, |view, cx| view.on_stream_event(ev, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_stream_event(&mut self, ev: StreamEvent, cx: &mut Context<Self>) {
        match ev {
            StreamEvent::Opened => {
                let reconnect = self.ever_opened;
                self.ever_opened = true;
                self.link = Link::Open;
                if reconnect {
                    // 断线期间的事件已经错过：重拉快照对齐；桌面端也会重新下发挂起项。
                    self.responded.clear();
                    self.load_snapshot(cx);
                }
            }
            StreamEvent::Event(ev) => self.apply_event(ev, cx),
            StreamEvent::Unknown { raw_type, .. } => {
                log::debug!("忽略未知事件类型 {raw_type}");
            }
            StreamEvent::Closed { reason } => self.link = Link::Reconnecting(reason),
            StreamEvent::Failed { code, message } => {
                log::warn!("会话流被拒绝（{code}）：{message}");
                self.submitter = None;
                self.link = Link::Failed(message.clone());
                self.app.update(cx, |app, cx| {
                    app.toast_error(
                        &MobileError::Stream(format!("无法打开会话流：{message}")),
                        cx,
                    )
                });
            }
        }
        cx.notify();
    }

    fn apply_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        let before = self.model.items.len();
        if let EventMsg::InteractionResolved(e) = &ev.msg {
            self.responded.remove(e.request_id.as_str());
            self.selections.remove(e.request_id.as_str());
            self.ask_inputs.remove(e.request_id.as_str());
            let prefix = format!("{}:", e.request_id);
            self.custom_inputs
                .retain(|key, _| !key.starts_with(&prefix));
            self.deny_inputs.remove(e.request_id.as_str());
        }
        self.model.apply(&ev);
        self.sync_rows(before, cx);
    }

    /// 把模型的变化同步给虚拟列表：新增的行 `append`，就地改写的行重新测量高度。
    pub(super) fn sync_rows(&mut self, before: usize, cx: &mut Context<Self>) {
        let after = self.model.items.len();
        let touched = self.model.drain_touched();
        self.scroller.update(cx, |scroller, cx| {
            if after > before {
                scroller.append(after - before, cx);
            }
            if let (Some(first), Some(last)) = (touched.first(), touched.last()) {
                scroller.remeasure_items(*first..last + 1, cx);
            }
        });
        cx.notify();
    }

    /// 会话 id：指定的目标，或新建会话经 `SessionConfigured` 拿到的 id。
    fn session_id(&self) -> Option<String> {
        self.target
            .session_id()
            .or(self.model.session_id.as_deref())
            .map(str::to_owned)
    }

    fn load_snapshot(&mut self, cx: &mut Context<Self>) {
        let (Some(client), Some(session_id)) = (self.client.clone(), self.session_id()) else {
            return;
        };
        let workspace = self.target.workspace().map(str::to_owned);
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            async move {
                client
                    .session_snapshot(&session_id, workspace.as_deref())
                    .await
            },
            |this, result, cx| match result {
                Ok(snapshot) => this.apply_snapshot(snapshot, cx),
                Err(e) => {
                    // 重连后的对齐失败不必打扰用户，事件流会继续补齐。
                    if !this.ever_opened {
                        this.show_error(&e, cx);
                    }
                }
            },
        );
    }

    /// 回到前台 / 手动刷新：重拉快照补齐错过的变化（连接层由会话流自己重连）。
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load_snapshot(cx);
    }

    fn apply_snapshot(&mut self, snapshot: SessionSnapshot, cx: &mut Context<Self>) {
        self.model.apply_snapshot(&snapshot);
        self.model.drain_touched();
        self.expanded.clear();
        let len = self.model.items.len();
        self.scroller.update(cx, |scroller, cx| {
            scroller.reset(len, cx);
            scroller.scroll_to_end(cx);
        });
        cx.notify();
    }

    /// 发送一条提交；失败时提示并返回 false。
    pub(super) fn send(&mut self, sub: Submission, cx: &mut Context<Self>) -> bool {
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

    fn show_error(&mut self, e: &MobileError, cx: &mut Context<Self>) {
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
        let theme = cx.theme().clone();
        let this = cx.entity();
        let scroller = self.scroller.clone();
        // 行渲染回调在列表布局阶段才执行，那时视图实体未被借用，可以安全地 `update`。
        let list = MessageScroller::new("chat-scroller", scroller, move |ix, window, cx| {
            this.update(cx, |view, cx| view.render_row(ix, window, cx))
        })
        .flex_1()
        .min_h_0();
        let empty_hint = self.model.items.is_empty().then(|| {
            let text = if matches!(self.target, ChatTarget::New { .. }) {
                "发送第一条消息开始新会话"
            } else {
                "暂无消息"
            };
            div()
                .flex_none()
                .px_3()
                .py_2()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .child(self.render_header(cx))
            .children(empty_hint)
            .child(list)
            .children(self.render_pending(window, cx))
            .child(self.render_actions(cx))
            .child(self.render_composer(cx))
    }
}

/// 顶部的状态条右侧：连接状态标签。
pub(super) fn link_pill(link: &Link, theme: &gpui_kit::component::Theme) -> AnyElement {
    let (label, color) = match link {
        Link::Connecting => ("连接中…", theme.info),
        Link::Open => ("实时", theme.success),
        Link::Reconnecting(_) => ("重连中…", theme.warning),
        Link::Failed(_) => ("已断开", theme.danger),
        Link::ReadOnly => ("只读", theme.warning),
    };
    pill(label, color)
}

/// 权限模式标签。
pub(super) fn mode_pill(mode: &str, theme: &gpui_kit::component::Theme) -> AnyElement {
    pill(
        format!("模式：{}", permission_mode_label(mode)),
        theme.muted_foreground,
    )
}
