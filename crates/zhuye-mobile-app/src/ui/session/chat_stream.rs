//! 聊天视图的流连接、快照对齐与能力同步逻辑（实现在 [`ChatView`] 上）。

use std::sync::Arc;

use gpui::{Context, Entity};
use zhuye_mobile_core::{
    MobileError,
    protocol::SessionSnapshot,
    ws::{SessionEvents, SessionStream, StreamEvent},
};
use zhuye_protocol::{Event, EventMsg};

use super::chat_view::{ChatView, Link};
use crate::state::{AppState, spawn_io};

impl ChatView {
    pub(super) fn sync_capabilities(&mut self, app: &Entity<AppState>, cx: &mut Context<Self>) {
        let state = app.read(cx);
        let writable = state.can_write(&self.peer_id) && !self.target.readonly();
        let mobile_web = state.mobile_web_enabled(&self.peer_id);
        if writable != self.writable || mobile_web != self.mobile_web {
            self.writable = writable;
            self.mobile_web = mobile_web;
            cx.notify();
        }
    }

    /// 建立客户端、拉快照（有会话 id 时）并连接会话流。
    pub(super) fn open(&mut self, cx: &mut Context<Self>) {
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
        self.stream_gen = self.stream_gen.wrapping_add(1);
        let generation = self.stream_gen;
        self.link = Link::Connecting;
        let stream = SessionStream::connect(&runtime, client, self.target.to_session_target());
        let (submitter, events) = stream.into_parts();
        self.submitter = Some(submitter);
        self.pump(generation, events, cx);
    }

    /// 独占事件接收端，把每条事件交给视图处理；视图销毁或重开连接后任务结束。
    fn pump(&mut self, generation: u64, mut events: SessionEvents, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            while let Some(ev) = events.recv().await {
                let keep = this.update(cx, |view, cx| {
                    if view.stream_gen != generation {
                        return false;
                    }
                    view.on_stream_event(ev, cx);
                    true
                });
                if !matches!(keep, Ok(true)) {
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
                if reconnect && self.mobile_web {
                    // 断线期间的事件已经错过：重拉快照对齐；responded 在 apply_snapshot 里对账。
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
        let before_rev = self.model.revision;
        let is_metadata = matches!(
            ev.msg,
            EventMsg::SessionConfigured(_) | EventMsg::PluginsConfigured(_)
        );
        if let EventMsg::InteractionResolved(e) = &ev.msg {
            self.responded.remove(e.request_id.as_str());
            self.selections.remove(e.request_id.as_str());
            self.ask_inputs.remove(e.request_id.as_str());
            self.input_subs.remove(e.request_id.as_str());
            let prefix = format!("{}:", e.request_id);
            self.custom_inputs
                .retain(|key, _| !key.starts_with(&prefix));
            self.input_subs.retain(|key, _| !key.starts_with(&prefix));
            self.deny_inputs.remove(e.request_id.as_str());
            self.input_subs.remove(&format!("deny:{}", e.request_id));
        }
        self.model.apply(&ev);
        if !is_metadata && self.model.revision != before_rev {
            self.content_seq = self.content_seq.wrapping_add(1);
        }
        self.sync_rows(before, cx);
    }

    /// 会话 id：指定的目标，或新建会话经 `SessionConfigured` 拿到的 id。
    fn session_id(&self) -> Option<String> {
        self.target
            .session_id()
            .or(self.model.session_id.as_deref())
            .map(str::to_owned)
    }

    pub(super) fn load_snapshot(&mut self, cx: &mut Context<Self>) {
        let (Some(client), Some(session_id)) = (self.client.clone(), self.session_id()) else {
            return;
        };
        if !self.mobile_web {
            return;
        }
        self.snapshot_seq = self.snapshot_seq.wrapping_add(1);
        let seq = self.snapshot_seq;
        let started_content_seq = self.content_seq;
        self.snapshot_loading = true;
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
            move |this, result, cx| {
                if this.snapshot_seq != seq {
                    return;
                }
                this.snapshot_loading = false;
                match result {
                    Ok(snapshot) => {
                        // 若拉快照期间已收到新的内容事件或本地乐观发送，则不覆盖最新画面。
                        if this.content_seq != started_content_seq {
                            cx.notify();
                            return;
                        }
                        this.apply_snapshot(snapshot, cx);
                    }
                    Err(e) => {
                        // 重连后的对齐失败不必打扰用户，事件流会继续补齐。
                        if !this.ever_opened {
                            this.show_error(&e, cx);
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    /// 回到前台 / 手动刷新：重拉快照；若会话流已失败则尝试重新建立连接。
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let app = self.app.clone();
        self.sync_capabilities(&app, cx);
        if matches!(self.link, Link::Failed(_)) && !self.target.readonly() {
            self.open(cx);
            cx.notify();
            return;
        }
        if self.mobile_web {
            self.load_snapshot(cx);
        }
    }

    fn apply_snapshot(&mut self, snapshot: SessionSnapshot, cx: &mut Context<Self>) {
        let first_load = self.model.items.is_empty();
        let was_following = self.scroller.read(cx).is_following_tail();
        self.model.apply_snapshot(&snapshot);
        self.model.drain_touched();
        self.md_cache.clear();
        let len = self.model.items.len();
        self.expanded.retain(|ix| *ix < len);
        self.responded
            .retain(|id| self.model.pending.iter().any(|c| c.request_id == *id));
        self.scroller.update(cx, |scroller, cx| {
            scroller.reset(len, cx);
            if first_load || was_following {
                scroller.scroll_to_end(cx);
            }
        });
        cx.notify();
    }
}
