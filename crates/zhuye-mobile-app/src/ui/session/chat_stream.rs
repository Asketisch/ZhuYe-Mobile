//! 聊天视图的流连接、快照对齐与能力同步逻辑（实现在 [`ChatView`] 上）。

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, Entity};
use zhuye_mobile_core::{
    MobileError,
    reducer::is_stream_lagged_event,
    ws::{SessionEvents, SessionStream, SessionTarget, StreamEvent},
};
use zhuye_protocol::Event;

use super::chat_view::{ChatView, Link};
use crate::state::{AppState, spawn_io};

/// 事件流落后自动重拉快照的最小间隔（对齐上游 PWA `app.js:495` 防风暴守卫）。
pub(super) const LAG_RELOAD_COOLDOWN: Duration = Duration::from_secs(2);

pub(super) fn should_reload_for_lag(
    mobile_web: bool,
    has_session_id: bool,
    snapshot_loading: bool,
    last_reload: Option<Instant>,
    now: Instant,
) -> bool {
    mobile_web
        && has_session_id
        && !snapshot_loading
        && last_reload.is_none_or(|t| now.duration_since(t) >= LAG_RELOAD_COOLDOWN)
}

/// 已有在途快照请求或已处于缓冲态时，避免重入调用 `begin_snapshot()` 清空既有缓冲事件。
pub(super) fn should_start_snapshot_load(snapshot_loading: bool, buffering: bool) -> bool {
    !snapshot_loading && !buffering
}

/// 刷新时是否需要重新执行 `open`：状态未知时无论是否远端只读都先拉 `/status` 与快照。
pub(super) fn should_reopen_on_refresh(
    status_known: bool,
    link_failed: bool,
    readonly: bool,
) -> bool {
    !status_known || (link_failed && !readonly)
}

impl ChatView {
    pub(super) fn sync_capabilities(&mut self, app: &Entity<AppState>, cx: &mut Context<Self>) {
        let state = app.read(cx);
        let writable = state.can_write(&self.peer_id) && !self.target.readonly();
        let status_known = state.status_known(&self.peer_id);
        let mobile_web = state.mobile_web_enabled(&self.peer_id);
        if writable != self.writable
            || status_known != self.status_known
            || mobile_web != self.mobile_web
        {
            self.writable = writable;
            self.status_known = status_known;
            self.mobile_web = mobile_web;
            cx.notify();
        }
    }

    /// 缺失 `/status` 时先确认权限与端点能力，再串行拉快照并连接会话流（对齐 PWA）。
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
        self.stream_gen = self.stream_gen.wrapping_add(1);
        let generation = self.stream_gen;
        self.snapshot_seq = self.snapshot_seq.wrapping_add(1);
        if self.sync.is_buffering() {
            let out = self.sync.abort_snapshot(&mut self.model);
            self.clear_resolved(&out.resolved_ids);
            if out.applied {
                self.reset_scroller(cx);
            }
        }
        self.link = Link::Connecting;

        if !self.app.read(cx).status_known(&self.peer_id) {
            let peer_id = self.peer_id.clone();
            spawn_io(
                cx,
                &runtime,
                async move { client.status().await },
                move |this, result, cx| {
                    if this.stream_gen != generation {
                        return;
                    }
                    match result {
                        Ok(status) => {
                            let app = this.app.clone();
                            app.update(cx, |state, cx| state.note_status(&peer_id, status, cx));
                            this.sync_capabilities(&app, cx);
                            this.open_after_status(generation, cx);
                        }
                        Err(e) => {
                            this.link = Link::Failed(e.to_string());
                            this.show_error(&e, cx);
                        }
                    }
                    cx.notify();
                },
            );
            return;
        }
        self.open_after_status(generation, cx);
    }

    fn open_after_status(&mut self, generation: u64, cx: &mut Context<Self>) {
        let need_initial_snapshot = self.session_id().is_some()
            && self.mobile_web
            && (!self.ever_opened || self.model.items.is_empty() || !self.snapshot_loaded);
        if need_initial_snapshot {
            let (Some(client), Some(session_id)) = (self.client.clone(), self.session_id()) else {
                self.finish_open(generation, cx);
                return;
            };
            self.snapshot_seq = self.snapshot_seq.wrapping_add(1);
            let seq = self.snapshot_seq;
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
                    if this.stream_gen != generation || this.snapshot_seq != seq {
                        return;
                    }
                    this.snapshot_loading = false;
                    match result {
                        Ok(snapshot) => {
                            this.snapshot_loaded = true;
                            this.snapshot_error = None;
                            let out = this.sync.finish_snapshot(&mut this.model, &snapshot);
                            this.clear_resolved(&out.resolved_ids);
                            this.reset_scroller(cx);
                        }
                        Err(e) => {
                            this.snapshot_error = Some(e.to_string());
                            this.show_error(&e, cx);
                        }
                    }
                    this.finish_open(generation, cx);
                    cx.notify();
                },
            );
            return;
        }
        self.finish_open(generation, cx);
    }

    fn finish_open(&mut self, generation: u64, cx: &mut Context<Self>) {
        // 与 PWA 一致：桌面端正在查看另一台远端主机时只展示快照，不挂会话流。
        if self.target.readonly() {
            self.link = Link::ReadOnly;
            cx.notify();
            return;
        }
        self.connect_stream(generation, cx);
    }

    fn connect_stream(&mut self, generation: u64, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let runtime = self.app.read(cx).runtime.clone();
        self.link = Link::Connecting;
        // H1：优先带上已从 `SessionConfigured` 记下的 session_id，避免重开时新开空会话。
        let stream = SessionStream::connect(&runtime, client, self.session_target());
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
                    // 断线期间的事件已经错过：缓冲新增量并重拉快照对齐。
                    self.load_snapshot(false, cx);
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
        let is_lag = is_stream_lagged_event(&ev);
        let before = self.model.items.len();
        let out = self.sync.on_event(&mut self.model, ev);
        self.clear_resolved(&out.resolved_ids);
        if out.overflowed {
            self.snapshot_seq = self.snapshot_seq.wrapping_add(1);
            self.snapshot_loading = false;
            self.reset_scroller(cx);
        } else if out.applied {
            self.sync_rows(before, cx);
        }
        if is_lag {
            let now = Instant::now();
            if should_reload_for_lag(
                self.mobile_web,
                self.session_id().is_some(),
                self.snapshot_loading,
                self.last_lag_reload,
                now,
            ) {
                self.last_lag_reload = Some(now);
                self.load_snapshot(false, cx);
            }
        }
    }

    fn clear_resolved(&mut self, resolved_ids: &[String]) {
        for request_id in resolved_ids {
            self.responded.remove(request_id.as_str());
            self.selections.remove(request_id.as_str());
            self.ask_inputs.remove(request_id.as_str());
            self.custom_inputs.retain(|(id, _), _| id != request_id);
            self.deny_inputs.remove(request_id.as_str());
            self.input_subs
                .retain(|key, _| key.request_id() != request_id.as_str());
        }
    }

    /// 会话 id：指定的目标，或新建会话经 `SessionConfigured` 拿到的 id。
    fn session_id(&self) -> Option<String> {
        self.target
            .session_id()
            .or(self.model.session_id.as_deref())
            .map(str::to_owned)
    }

    fn session_target(&self) -> SessionTarget {
        let mut target = self.target.to_session_target();
        if target.session_id.is_none() {
            target.session_id = self.model.session_id.clone();
        }
        target
    }

    /// 在流已连接时拉取快照对齐：拉取期间缓冲入站事件，落地后合并重放。
    pub(super) fn load_snapshot(&mut self, user_initiated: bool, cx: &mut Context<Self>) {
        let (Some(client), Some(session_id)) = (self.client.clone(), self.session_id()) else {
            return;
        };
        if !self.mobile_web {
            return;
        }
        if !should_start_snapshot_load(self.snapshot_loading, self.sync.is_buffering()) {
            return;
        }
        self.snapshot_seq = self.snapshot_seq.wrapping_add(1);
        let seq = self.snapshot_seq;
        let generation = self.stream_gen;
        self.sync.begin_snapshot();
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
                if this.stream_gen != generation || this.snapshot_seq != seq {
                    return;
                }
                this.snapshot_loading = false;
                match result {
                    Ok(snapshot) => {
                        this.snapshot_loaded = true;
                        this.snapshot_error = None;
                        let out = this.sync.finish_snapshot(&mut this.model, &snapshot);
                        this.clear_resolved(&out.resolved_ids);
                        this.reset_scroller(cx);
                    }
                    Err(e) => {
                        let out = this.sync.abort_snapshot(&mut this.model);
                        this.clear_resolved(&out.resolved_ids);
                        if out.applied {
                            this.reset_scroller(cx);
                        }
                        if !this.snapshot_loaded {
                            this.snapshot_error = Some(e.to_string());
                        }
                        if user_initiated || !this.ever_opened {
                            this.show_error(&e, cx);
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    /// 回到前台 / 手动刷新：重拉快照；若状态未知或会话流已失败则重新打开。
    pub(crate) fn refresh(&mut self, user_initiated: bool, cx: &mut Context<Self>) {
        let app = self.app.clone();
        self.sync_capabilities(&app, cx);
        if should_reopen_on_refresh(
            self.status_known,
            matches!(self.link, Link::Failed(_)),
            self.target.readonly(),
        ) {
            self.open(cx);
            cx.notify();
            return;
        }
        if self.mobile_web {
            self.load_snapshot(user_initiated, cx);
        }
    }

    fn reset_scroller(&mut self, cx: &mut Context<Self>) {
        let first_load = !self.ever_opened;
        let was_following = self.scroller.read(cx).is_following_tail();
        self.model.drain_touched();
        self.md_cache.clear();
        let len = self.model.items.len();
        self.expanded.retain(|ix| *ix < len);
        let pending_ids: HashSet<&str> = self
            .model
            .pending
            .iter()
            .map(|c| c.request_id.as_str())
            .collect();
        self.responded
            .retain(|id| pending_ids.contains(id.as_str()));
        self.selections
            .retain(|id, _| pending_ids.contains(id.as_str()));
        self.ask_inputs
            .retain(|id, _| pending_ids.contains(id.as_str()));
        self.custom_inputs
            .retain(|(id, _), _| pending_ids.contains(id.as_str()));
        self.deny_inputs
            .retain(|id, _| pending_ids.contains(id.as_str()));
        self.input_subs
            .retain(|key, _| pending_ids.contains(key.request_id()));
        self.scroller.update(cx, |scroller, cx| {
            scroller.reset(len, cx);
            if first_load || was_following {
                scroller.scroll_to_end(cx);
            }
        });
        cx.notify();
    }
}

#[cfg(test)]
#[path = "chat_stream_tests.rs"]
mod tests;
