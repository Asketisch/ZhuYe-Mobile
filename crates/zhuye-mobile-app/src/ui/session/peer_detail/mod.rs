//! 设备详情：桌面端信息、工作区切换、实时会话与历史会话；从这里进入会话、文件、搜索、Git 与终端。
//!
//! 行为对齐 PWA 的 `refreshAll` / `loadHistory`：先取 bootstrap，再并行取实时会话与工作区，
//! 默认选中桌面端当前工作区，然后按工作区拉历史会话。

use std::collections::HashSet;
use std::sync::Arc;

mod sections;

use gpui::{App, Context, Entity, EventEmitter, Window, prelude::*};
use gpui_kit::component::{Disableable, Sizable, button::Button};
use zhuye_mobile_core::{
    MobileError, PeerClient,
    protocol::{BootstrapInfo, LiveSessionSummary, SharedWorkspaceEntry, StatusInfo},
};
use zhuye_protocol::SessionInfo;

use crate::state::{AppState, Nav, Route, ToastLevel, spawn_io};
use crate::ui::{error_box, loading_row, page, section_title};

/// 历史会话最多拉取条数（与 PWA 的 `limit=30` 相近）。
const HISTORY_LIMIT: usize = 50;

/// 一次刷新拿到的全部数据。
struct Loaded {
    status: StatusInfo,
    bootstrap: Option<BootstrapInfo>,
    live: Vec<LiveSessionSummary>,
    workspaces: Vec<SharedWorkspaceEntry>,
    warnings: Vec<String>,
}

async fn load(client: Arc<PeerClient>) -> Result<Loaded, MobileError> {
    // `/status` 不受「移动端 Web 控制端点」开关影响，作为可达性与能力的依据；
    // 只有能力关闭（或 404）时才按「空」降级，其余错误收集到 warnings 告知用户。
    let status = client.status().await?;
    let (bootstrap_res, live_res, workspaces_res) = futures::join!(
        client.bootstrap(),
        client.live_sessions(),
        client.workspaces()
    );
    let mut warnings = Vec::new();
    let bootstrap = match bootstrap_res {
        Ok(b) => Some(b),
        Err(MobileError::Http { status: 404, .. }) if !status.mobile_web_enabled => None,
        Err(e) if status.mobile_web_enabled => {
            warnings.push(format!("桌面端摘要读取失败：{e}"));
            None
        }
        Err(_) => None,
    };
    let live = match live_res {
        Ok(v) => v,
        Err(MobileError::Http { status: 404, .. }) if !status.mobile_web_enabled => Vec::new(),
        Err(e) if status.mobile_web_enabled => {
            warnings.push(format!("实时会话读取失败：{e}"));
            Vec::new()
        }
        Err(_) => Vec::new(),
    };
    let workspaces = match workspaces_res {
        Ok(v) => v,
        Err(MobileError::Http { status: 404, .. }) if !status.share_workspaces => Vec::new(),
        Err(e) if status.share_workspaces => {
            warnings.push(format!("工作区列表读取失败：{e}"));
            Vec::new()
        }
        Err(_) => Vec::new(),
    };
    Ok(Loaded {
        status,
        bootstrap,
        live,
        workspaces,
        warnings,
    })
}

pub struct PeerDetailView {
    app: Entity<AppState>,
    peer_id: String,
    loaded: Option<Arc<Loaded>>,
    active_workspace: Option<String>,
    history: Vec<SessionInfo>,
    /// 服务端是否还有更多历史会话（上一批拉满 [`HISTORY_LIMIT`] 时认为可能有）。
    history_has_more: bool,
    history_loading: bool,
    /// 请求代际号：防止切工作区、刷新、翻页间的旧响应覆盖新状态。
    load_seq: u64,
    history_seq: u64,
    error: Option<String>,
    error_is_auth: bool,
    loading: bool,
}

impl PeerDetailView {
    pub fn new(
        app: Entity<AppState>,
        peer_id: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            app,
            peer_id: peer_id.to_owned(),
            loaded: None,
            active_workspace: None,
            history: Vec::new(),
            history_has_more: false,
            history_loading: false,
            load_seq: 0,
            history_seq: 0,
            error: None,
            error_is_auth: false,
            loading: false,
        };
        this.refresh(cx);
        this
    }

    fn client(&self, cx: &App) -> Result<Arc<PeerClient>, MobileError> {
        self.app.read(cx).client(&self.peer_id).map(Arc::new)
    }

    /// 刷新整页（bootstrap / 实时会话 / 工作区 / 历史会话）。
    /// 供进入页面与「回到前台自动刷新」（导航壳 [`crate::ui::shell::AppShell`]）调用。
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let client = match self.client(cx) {
            Ok(client) => client,
            Err(e) => {
                self.error = Some(e.to_string());
                self.error_is_auth = false;
                cx.notify();
                return;
            }
        };
        self.load_seq = self.load_seq.wrapping_add(1);
        let seq = self.load_seq;
        self.loading = true;
        self.error = None;
        self.error_is_auth = false;
        let runtime = self.app.read(cx).runtime.clone();
        let peer_id = self.peer_id.clone();
        spawn_io(cx, &runtime, load(client), move |this, result, cx| {
            if this.load_seq != seq {
                return;
            }
            this.loading = false;
            match result {
                Ok(loaded) => {
                    // 记下能力快照：会话页据此决定是否只读、能否用移动端端点。
                    let status = loaded.status.clone();
                    this.app
                        .update(cx, |app, cx| app.note_status(&peer_id, status, cx));
                    if !loaded.warnings.is_empty() {
                        let msg = loaded.warnings.join("；");
                        this.app
                            .update(cx, |app, cx| app.toast(ToastLevel::Error, msg, cx));
                    }
                    // 保持当前选择；没有或已失效时选桌面端当前工作区，其次第一个。
                    if !loaded
                        .workspaces
                        .iter()
                        .any(|w| Some(&w.path) == this.active_workspace.as_ref())
                    {
                        this.active_workspace = loaded
                            .workspaces
                            .iter()
                            .find(|w| w.is_current)
                            .or(loaded.workspaces.first())
                            .map(|w| w.path.clone());
                    }
                    this.loaded = Some(Arc::new(loaded));
                    if this.active_workspace.is_some() {
                        this.load_history(cx);
                    } else {
                        this.history_seq = this.history_seq.wrapping_add(1);
                        this.history_loading = false;
                        this.history.clear();
                        this.history_has_more = false;
                    }
                }
                Err(e) => {
                    this.error_is_auth = e.is_auth_rejected();
                    this.error = Some(e.to_string());
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    /// `GET /v1/sessions?workspace=…`：当前工作区的第一页历史会话。
    fn load_history(&mut self, cx: &mut Context<Self>) {
        let (Ok(client), Some(workspace)) = (self.client(cx), self.active_workspace.clone()) else {
            return;
        };
        self.history_seq = self.history_seq.wrapping_add(1);
        let seq = self.history_seq;
        let expected_ws = workspace.clone();
        self.history_loading = true;
        self.history_has_more = false;
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            async move {
                client
                    .sessions(Some(&workspace), Some(HISTORY_LIMIT), None)
                    .await
            },
            move |this, result, cx| {
                if this.history_seq != seq || this.active_workspace.as_deref() != Some(&expected_ws)
                {
                    return;
                }
                this.history_loading = false;
                match result {
                    Ok(history) => {
                        this.history_has_more = history_has_more(history.len());
                        this.history = history;
                    }
                    Err(e) => this.app.update(cx, |app, cx| app.toast_error(&e, cx)),
                }
                cx.notify();
            },
        );
    }

    /// 追加下一页历史会话（`offset` = 当前已加载条数）。
    fn load_history_more(&mut self, cx: &mut Context<Self>) {
        if self.history_loading || !self.history_has_more {
            return;
        }
        let (Ok(client), Some(workspace)) = (self.client(cx), self.active_workspace.clone()) else {
            return;
        };
        self.history_seq = self.history_seq.wrapping_add(1);
        let seq = self.history_seq;
        let expected_ws = workspace.clone();
        self.history_loading = true;
        let offset = self.history.len();
        let known: HashSet<zhuye_protocol::ThreadId> =
            self.history.iter().map(|s| s.session_id).collect();
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            async move {
                client
                    .sessions(Some(&workspace), Some(HISTORY_LIMIT), Some(offset))
                    .await
            },
            move |this, result, cx| {
                if this.history_seq != seq || this.active_workspace.as_deref() != Some(&expected_ws)
                {
                    return;
                }
                this.history_loading = false;
                match result {
                    Ok(batch) => {
                        // 是否还有下一页看服务端这一批的长度，不能看去重后的条数：
                        // 分页间隙里新增的会话会让去重结果变短，但后面仍可能有更多。
                        let batch_len = batch.len();
                        // 只追加新的：桌面端在分页间隙新增会话时会错位。
                        let fresh = batch
                            .into_iter()
                            .filter(|s| !known.contains(&s.session_id))
                            .collect::<Vec<_>>();
                        this.history_has_more = history_has_more(batch_len);
                        this.history.extend(fresh);
                    }
                    Err(e) => this.app.update(cx, |app, cx| app.toast_error(&e, cx)),
                }
                cx.notify();
            },
        );
    }

    fn select_workspace(&mut self, path: String, cx: &mut Context<Self>) {
        if self.active_workspace.as_deref() == Some(path.as_str()) {
            return;
        }
        self.active_workspace = Some(path);
        self.history.clear();
        self.history_has_more = false;
        self.load_history(cx);
        cx.notify();
    }

    /// 工作区相关入口共用的前置条件：没有选中工作区时提示并返回 `None`。
    fn workspace(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let Some(workspace) = self.active_workspace.clone() else {
            self.app.update(cx, |app, cx| {
                app.toast(ToastLevel::Info, "请先选择工作区", cx)
            });
            return None;
        };
        Some(workspace)
    }

    fn push_tool(&mut self, make: impl FnOnce(String, String) -> Route, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace(cx) else {
            return;
        };
        cx.emit(Nav::Push(make(self.peer_id.clone(), workspace)));
    }
}

impl EventEmitter<Nav> for PeerDetailView {}

impl Render for PeerDetailView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut page =
            page("peer-detail-page").children(self.error.clone().map(|msg| error_box(msg, cx)));
        if self.error.is_some() {
            let show_reauth = self.error_is_auth;
            let prefill = self
                .app
                .read(cx)
                .peer(&self.peer_id)
                .map(|peer| peer.base_url);
            page = page.child(
                gpui::div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("peer-retry")
                            .outline()
                            .small()
                            .label("重试")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )
                    .when(show_reauth, |row| {
                        row.child(
                            Button::new("peer-reauth")
                                .small()
                                .label("更新口令 / 重新扫码")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(Nav::Push(Route::AddPeer {
                                        prefill: prefill.clone(),
                                        auto_probe: false,
                                    }));
                                })),
                        )
                    }),
            );
        }
        if self.loading && self.loaded.is_none() {
            page = page.child(loading_row("正在连接桌面端…", cx));
        }
        let Some(loaded) = self.loaded.clone() else {
            return page;
        };
        page.child(self.header(&loaded, cx))
            .child(
                Button::new("peer-refresh")
                    .outline()
                    .small()
                    .disabled(self.loading)
                    .loading(self.loading)
                    .label(if self.loading {
                        "刷新中…"
                    } else {
                        "刷新"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(section_title("工作区", cx))
            .child(self.workspace_bar(&loaded, cx))
            .child(self.tools(&loaded, cx))
            .child(section_title("实时会话", cx))
            .child(self.live_list(&loaded, cx))
            .child(section_title("历史会话", cx))
            .child(self.history_list(cx))
    }
}

/// 一批拉满 [`HISTORY_LIMIT`] 才认为后面可能还有更多（服务端没回总数）。
fn history_has_more(batch_len: usize) -> bool {
    batch_len >= HISTORY_LIMIT
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
