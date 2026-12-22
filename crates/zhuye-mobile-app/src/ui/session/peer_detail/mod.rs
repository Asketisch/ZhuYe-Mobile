//! 设备详情：桌面端信息、工作区切换、实时会话与历史会话；从这里进入会话、文件、搜索、Git 与终端。
//!
//! 行为对齐 PWA 的 `refreshAll` / `loadHistory`：先取 bootstrap，再并行取实时会话与工作区，
//! 默认选中桌面端当前工作区，然后按工作区拉历史会话。

use std::sync::Arc;

mod sections;

use gpui::{App, Context, Entity, EventEmitter, Window, prelude::*};
use gpui_kit::component::Sizable;
use gpui_kit::component::button::Button;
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
}

async fn load(client: Arc<PeerClient>) -> Result<Loaded, MobileError> {
    // `/status` 不受「移动端 Web 控制端点」开关影响，作为可达性与能力的依据；
    // 其余三项在桌面端关闭该开关时会 404，按「空」处理而不是让整页失败。
    let status = client.status().await?;
    let (bootstrap, live, workspaces) = futures::join!(
        client.bootstrap(),
        client.live_sessions(),
        client.workspaces()
    );
    Ok(Loaded {
        status,
        bootstrap: bootstrap.ok(),
        live: live.unwrap_or_default(),
        workspaces: workspaces.unwrap_or_default(),
    })
}

pub struct PeerDetailView {
    app: Entity<AppState>,
    peer_id: String,
    loaded: Option<Loaded>,
    active_workspace: Option<String>,
    history: Vec<SessionInfo>,
    history_loading: bool,
    error: Option<String>,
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
            history_loading: false,
            error: None,
            loading: false,
        };
        this.refresh(cx);
        this
    }

    fn client(&self, cx: &App) -> Result<Arc<PeerClient>, MobileError> {
        self.app.read(cx).client(&self.peer_id).map(Arc::new)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let client = match self.client(cx) {
            Ok(client) => client,
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        self.loading = true;
        self.error = None;
        let runtime = self.app.read(cx).runtime.clone();
        let peer_id = self.peer_id.clone();
        spawn_io(cx, &runtime, load(client), move |this, result, cx| {
            this.loading = false;
            match result {
                Ok(loaded) => {
                    // 记下能力快照：会话页据此决定是否只读、能否用移动端端点。
                    let status = loaded.status.clone();
                    this.app
                        .update(cx, |app, cx| app.note_status(&peer_id, status, cx));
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
                    this.loaded = Some(loaded);
                    this.load_history(cx);
                }
                Err(e) => this.error = Some(e.to_string()),
            }
            cx.notify();
        });
        cx.notify();
    }

    /// `GET /v1/sessions?workspace=…`：当前工作区的历史会话。
    fn load_history(&mut self, cx: &mut Context<Self>) {
        let (Ok(client), Some(workspace)) = (self.client(cx), self.active_workspace.clone()) else {
            return;
        };
        self.history_loading = true;
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            async move {
                client
                    .sessions(Some(&workspace), Some(HISTORY_LIMIT), None)
                    .await
            },
            |this, result, cx| {
                this.history_loading = false;
                match result {
                    Ok(history) => this.history = history,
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
            page = page.child(
                Button::new("peer-retry")
                    .outline()
                    .small()
                    .label("重试")
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            );
        }
        if self.loading && self.loaded.is_none() {
            page = page.child(loading_row("正在连接桌面端…", cx));
        }
        let Some(loaded) = &self.loaded else {
            return page;
        };
        // 渲染期间还要多次 `&mut self`（监听器），先把数据克隆出来，避免借用冲突。
        let loaded = Loaded {
            status: loaded.status.clone(),
            bootstrap: loaded.bootstrap.clone(),
            live: loaded.live.clone(),
            workspaces: loaded.workspaces.clone(),
        };
        page.child(self.header(&loaded, cx))
            .child(section_title("工作区", cx))
            .child(self.workspace_bar(&loaded, cx))
            .child(self.tools(&loaded, cx))
            .child(section_title("实时会话", cx))
            .child(self.live_list(&loaded, cx))
            .child(section_title("历史会话", cx))
            .child(self.history_list(cx))
    }
}
