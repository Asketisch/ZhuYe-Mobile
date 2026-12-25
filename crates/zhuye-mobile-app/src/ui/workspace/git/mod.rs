//! Git：分支状态、暂存 / 取消暂存、按文件查看改动、提交与提交记录。
//!
//! 数据全部来自桌面端（均为 POST）：`/v1/git/status`、`/v1/git/working-diff`、
//! `/v1/git/stage|unstage|commit`、`/v1/git/log`。整棵工作树的 diff 只拉一次，
//! 按文件切分后折叠在各自的条目下。行级渲染见 [`rows`]。

mod rows;

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{
    AnyWindowHandle, App, Context, Entity, EventEmitter, Subscription, Window, div, prelude::*, px,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    Disableable, IconName, Sizable,
    input::{InputEvent, Textarea, TextareaState},
};
use zhuye_mobile_core::{
    MobileError, PeerClient,
    protocol::{GitLogEntry, GitStatus, StatusInfo},
};

use crate::platform;
use crate::state::{AppState, Nav, ToastLevel, spawn_io};
use crate::theme;
use crate::ui::workspace::diff::{FileDiff, parse_unified_diff_report};
use crate::ui::{
    card, empty_hint, error_box, grouped_card, hairline_divider, loading_row, page, section_title,
};
use rows::{branch_card, entry_row, log_row};

/// 提交记录最多显示条数。
const LOG_LIMIT: usize = 30;

/// 一次刷新拿到的全部数据。
struct Loaded {
    peer_status: Option<StatusInfo>,
    status: GitStatus,
    /// 整棵工作树的 diff，已按文件切分；桌面端不支持该接口时为空。
    diffs: Vec<FileDiff>,
    /// 上游 `working-diff` 是否触发 4 MiB 截断。
    diff_truncated: bool,
    log: Vec<GitLogEntry>,
    warnings: Vec<String>,
}

async fn load(
    client: Arc<PeerClient>,
    workspace: String,
    need_status: bool,
) -> Result<Loaded, MobileError> {
    let peer_status = if need_status {
        match client.status().await {
            Ok(s) => Some(s),
            Err(e) => {
                log::warn!("读取桌面端状态失败：{e}");
                None
            }
        }
    } else {
        None
    };
    let (status, diff, log) = futures::future::join3(
        client.git_status(&workspace),
        client.git_working_diff(&workspace),
        client.git_log(&workspace, Some(LOG_LIMIT)),
    )
    .await;
    let status = status?;
    let mut warnings = Vec::new();
    let (diffs, diff_truncated) = match diff {
        Ok(text) => {
            let parsed = parse_unified_diff_report(&text);
            (parsed.sections, parsed.truncated)
        }
        Err(e) => {
            log::warn!("读取 Git diff 失败：{e}");
            warnings.push(format!("读取改动详情失败：{e}"));
            (Vec::new(), false)
        }
    };
    let log = match log {
        Ok(entries) => entries,
        Err(e) => {
            log::warn!("读取 Git 提交记录失败：{e}");
            warnings.push(format!("读取提交记录失败：{e}"));
            Vec::new()
        }
    };
    Ok(Loaded {
        peer_status,
        status,
        diffs,
        diff_truncated,
        log,
        warnings,
    })
}

pub struct GitView {
    app: Entity<AppState>,
    peer_id: String,
    workspace: String,
    window: AnyWindowHandle,
    loaded: Option<Loaded>,
    /// 展开了 diff 的条目键 `(staged, path)`，避免 `MM` 文件在暂存/未暂存两组冲突。
    expanded: HashSet<(bool, String)>,
    message: Entity<TextareaState>,
    loading: bool,
    /// 暂存 / 提交等写操作进行中。
    busy: bool,
    /// 刷新请求代际号：避免旧刷新覆盖暂存/提交后的新状态。
    request_id: u64,
    last_message_empty: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl GitView {
    pub fn new(
        app: Entity<AppState>,
        peer_id: &str,
        workspace: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("提交说明")
        });
        let subscription = cx.subscribe_in(&message, window, |this, _, ev, window, cx| {
            this.on_message_event(ev, window, cx)
        });
        let observe_app = cx.observe(&app, |_, _, cx| cx.notify());
        let mut this = Self {
            app,
            peer_id: peer_id.to_owned(),
            workspace: workspace.to_owned(),
            window: window.window_handle(),
            loaded: None,
            expanded: HashSet::new(),
            message,
            loading: false,
            busy: false,
            request_id: 0,
            last_message_empty: true,
            error: None,
            _subscriptions: vec![subscription, observe_app],
        };
        this.refresh(cx);
        this
    }

    fn writable(&self, cx: &App) -> bool {
        self.app.read(cx).can_write(&self.peer_id)
    }

    fn client(&self, cx: &App) -> Result<Arc<PeerClient>, MobileError> {
        self.app.read(cx).client(&self.peer_id).map(Arc::new)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let client = match self.client(cx) {
            Ok(client) => client,
            Err(e) => {
                self.loading = false;
                self.error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        self.request_id = self.request_id.wrapping_add(1);
        let req_id = self.request_id;
        self.loading = true;
        self.error = None;
        let workspace = self.workspace.clone();
        let need_status = !self.app.read(cx).status_known(&self.peer_id);
        let peer_id = self.peer_id.clone();
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            load(client, workspace, need_status),
            move |this, result, cx| {
                if this.request_id != req_id {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(mut loaded) => {
                        if let Some(peer_status) = loaded.peer_status.take() {
                            this.app
                                .update(cx, |app, cx| app.note_status(&peer_id, peer_status, cx));
                        }
                        if !loaded.warnings.is_empty() {
                            let msg = loaded.warnings.join("；");
                            this.app
                                .update(cx, |app, cx| app.toast(ToastLevel::Error, msg, cx));
                        }
                        this.expanded.retain(|(staged, path)| {
                            loaded
                                .status
                                .entries
                                .iter()
                                .any(|entry| entry.staged == *staged && entry.path == *path)
                        });
                        this.loaded = Some(loaded);
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn on_message_event(&mut self, ev: &InputEvent, _: &mut Window, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Focus => platform::show_keyboard(),
            InputEvent::Blur => platform::hide_keyboard(),
            InputEvent::Change => {
                let empty = self.message.read(cx).value().trim().is_empty();
                if empty != self.last_message_empty {
                    self.last_message_empty = empty;
                    cx.notify();
                }
            }
            InputEvent::PressEnter { .. } => {}
        }
    }

    fn toggle(&mut self, staged: bool, path: &str, cx: &mut Context<Self>) {
        let key = (staged, path.to_owned());
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
        cx.notify();
    }

    /// 暂存 / 取消暂存后整体刷新，以桌面端返回的状态为准。
    fn set_staged(&mut self, path: String, staged: bool, cx: &mut Context<Self>) {
        if self.busy || !self.writable(cx) {
            return;
        }
        let client = match self.client(cx) {
            Ok(client) => client,
            Err(e) => {
                self.app.update(cx, |app, cx| app.toast_error(&e, cx));
                return;
            }
        };
        self.busy = true;
        // 失效进行中的旧刷新，避免覆盖操作后的新状态。
        self.request_id = self.request_id.wrapping_add(1);
        let workspace = self.workspace.clone();
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            async move {
                let paths = [path];
                if staged {
                    client.git_unstage(&workspace, &paths).await
                } else {
                    client.git_stage(&workspace, &paths).await
                }
            },
            |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(_) => this.refresh(cx),
                    Err(e) => this.app.update(cx, |app, cx| app.toast_error(&e, cx)),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        if self.busy || !self.writable(cx) {
            return;
        }
        let has_staged = self
            .loaded
            .as_ref()
            .is_some_and(|l| l.status.entries.iter().any(|e| e.staged));
        if !has_staged {
            self.app.update(cx, |app, cx| {
                app.toast(ToastLevel::Info, "没有已暂存的改动", cx)
            });
            return;
        }
        let text = self.message.read(cx).value().trim().to_owned();
        if text.is_empty() {
            self.app.update(cx, |app, cx| {
                app.toast(ToastLevel::Info, "请填写提交说明", cx)
            });
            return;
        }
        let client = match self.client(cx) {
            Ok(client) => client,
            Err(e) => {
                self.app.update(cx, |app, cx| app.toast_error(&e, cx));
                return;
            }
        };
        platform::hide_keyboard();
        self.busy = true;
        self.request_id = self.request_id.wrapping_add(1);
        let workspace = self.workspace.clone();
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            async move { client.git_commit(&workspace, &text).await },
            |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(summary) => {
                        this.clear_message(cx);
                        this.last_message_empty = true;
                        this.app.update(cx, |app, cx| {
                            app.toast(ToastLevel::Success, format!("已提交：{summary}"), cx)
                        });
                        this.refresh(cx);
                    }
                    Err(e) => this.app.update(cx, |app, cx| app.toast_error(&e, cx)),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    /// 清空提交说明。`set_value` 需要 `Window`，经窗口句柄取得。
    fn clear_message(&self, cx: &mut Context<Self>) {
        let message = self.message.clone();
        let _ = self.window.update(cx, move |_, window, cx| {
            message.update(cx, |state, cx| state.set_value("", window, cx));
        });
    }
}

impl EventEmitter<Nav> for GitView {}

impl Render for GitView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette();
        let empty_message = self.message.read(cx).value().trim().is_empty();
        let mut body = page("git-page");
        if let Some(msg) = &self.error {
            body = body.child(error_box(msg.clone(), cx));
        }
        if self.loading && self.loaded.is_none() {
            body = body.child(loading_row("正在读取 Git 状态…", cx));
        }
        let Some(loaded) = &self.loaded else {
            return body;
        };
        if !loaded.status.is_repo {
            return body.child(empty_hint("这个工作区不是 Git 仓库", cx));
        }

        let writable = self.writable(cx);
        let staged: Vec<_> = loaded.status.entries.iter().filter(|e| e.staged).collect();
        let unstaged: Vec<_> = loaded.status.entries.iter().filter(|e| !e.staged).collect();
        let has_staged = !staged.is_empty();

        body = body.child(branch_card(self, cx));
        if loaded.diff_truncated {
            body = body.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(theme::CARD_RADIUS))
                    .border_1()
                    .border_color(p.warn.opacity(0.32))
                    .bg(p.warn.opacity(0.10))
                    .text_xs()
                    .text_color(p.warn)
                    .child("工作树改动超过 4 MiB，仅展示前部内容，靠后的文件可能不完整"),
            );
        }
        if writable {
            body = body.child(
                card(cx)
                    .when(has_staged, |d| d.border_color(p.accent_line))
                    .child(
                        Textarea::new(&self.message)
                            .disabled(self.busy)
                            .appearance(false),
                    )
                    .child(
                        div().flex().justify_end().child(
                            Button::new("git-commit")
                                .primary()
                                .small()
                                .icon(IconName::Check)
                                .label(if self.busy {
                                    "提交中…"
                                } else {
                                    "提交已暂存的改动"
                                })
                                .disabled(empty_message || !has_staged || self.busy)
                                .on_click(cx.listener(|this, _, _, cx| this.commit(cx))),
                        ),
                    ),
            );
        } else {
            let status_known = self.app.read(cx).status_known(&self.peer_id);
            let notice = if status_known {
                "只读：桌面端未允许远程写入"
            } else {
                "正在检查桌面端权限…"
            };
            body = body.child(
                div()
                    .px(px(2.0))
                    .text_xs()
                    .text_color(if status_known { p.warn } else { p.fg_4 })
                    .child(notice),
            );
        }

        if staged.is_empty() && unstaged.is_empty() {
            body = body
                .child(section_title("改动 (0)", cx))
                .child(empty_hint("工作区是干净的", cx));
        } else {
            if !staged.is_empty() {
                let mut group = grouped_card();
                for (idx, entry) in staged.iter().enumerate() {
                    if idx > 0 {
                        group = group.child(hairline_divider());
                    }
                    group = group.child(entry_row(self, entry, writable, cx));
                }
                body = body
                    .child(section_title(format!("已暂存 ({})", staged.len()), cx))
                    .child(group);
            }
            if !unstaged.is_empty() {
                let mut group = grouped_card();
                for (idx, entry) in unstaged.iter().enumerate() {
                    if idx > 0 {
                        group = group.child(hairline_divider());
                    }
                    group = group.child(entry_row(self, entry, writable, cx));
                }
                body = body
                    .child(section_title(format!("未暂存 ({})", unstaged.len()), cx))
                    .child(group);
            }
        }

        body = body.child(section_title("提交记录", cx));
        if loaded.log.is_empty() {
            return body.child(empty_hint("暂无提交记录", cx));
        }
        let mut logs = grouped_card();
        for (idx, entry) in loaded.log.iter().enumerate() {
            if idx > 0 {
                logs = logs.child(hairline_divider());
            }
            logs = logs.child(log_row(entry, cx));
        }
        body.child(logs)
    }
}
