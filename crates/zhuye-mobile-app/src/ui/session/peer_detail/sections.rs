//! 设备详情页的各个区块：设备信息、工作区切换、工具入口、实时会话与历史会话列表。

use gpui::{AnyElement, App, Context, ElementId, Window, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt};

use crate::state::{ChatTarget, Nav, Route};
use crate::ui::{
    card, empty_hint, keyed, loading_row, pill, relative_time, slot_label, thread_id_text,
};

use super::{Loaded, PeerDetailView};

impl PeerDetailView {
    pub(super) fn header(&self, loaded: &Loaded, cx: &App) -> AnyElement {
        let theme = cx.theme().clone();
        let status = &loaded.status;
        let (host, dns) = match &loaded.bootstrap {
            Some(boot) => (boot.host_name.clone(), boot.dns_name.clone()),
            None => (self.peer_label(cx), String::new()),
        };
        let mut pills: Vec<AnyElement> = Vec::new();
        if !status.trust_mode.as_str().is_empty() {
            pills.push(pill(status.trust_mode.as_str(), theme.muted_foreground));
        }
        if !status.allow_remote_write {
            pills.push(pill("只读", theme.warning));
        }
        if !status.share_workspaces {
            pills.push(pill("未共享工作区", theme.warning));
        }
        if !status.mobile_web_enabled {
            pills.push(pill("实时会话不可用", theme.muted_foreground));
        }
        let model = if status.model.is_empty() {
            String::new()
        } else {
            format!(" · {}", status.model)
        };
        card(cx)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .size_10()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(theme.radius_lg)
                            .bg(theme.secondary)
                            .text_color(theme.secondary_foreground)
                            .child(Icon::new(IconName::HardDrive)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(div().font_semibold().truncate().child(host))
                            .when(!dns.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .truncate()
                                        .child(dns),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("v{}{model}", status.version)),
                            ),
                    ),
            )
            .when(!pills.is_empty(), |d| {
                d.child(div().flex().flex_row().flex_wrap().gap_1().children(pills))
            })
            .into_any_element()
    }

    fn peer_label(&self, cx: &App) -> String {
        self.app
            .read(cx)
            .peer(&self.peer_id)
            .map(|peer| peer.host_label())
            .unwrap_or_default()
    }

    pub(super) fn workspace_bar(&self, loaded: &Loaded, cx: &mut Context<Self>) -> AnyElement {
        if loaded.workspaces.is_empty() {
            return empty_hint("桌面端没有共享任何工作区", cx);
        }
        div()
            .id("workspace-bar")
            .w_full()
            .flex()
            .flex_row()
            .gap_2()
            .overflow_x_scroll()
            .py_1()
            .children(loaded.workspaces.iter().map(|workspace| {
                let active = self.active_workspace.as_deref() == Some(workspace.path.as_str());
                let label = if workspace.label.is_empty() {
                    workspace.path.clone()
                } else {
                    workspace.label.clone()
                };
                let path = workspace.path.clone();
                div().flex_none().child(
                    Button::new(keyed("workspace", path.clone()))
                        .outline()
                        .when(active, |b| b.primary())
                        .small()
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_workspace(path.clone(), cx);
                        })),
                )
            }))
            .into_any_element()
    }

    pub(super) fn tools(&self, loaded: &Loaded, cx: &mut Context<Self>) -> AnyElement {
        let status = &loaded.status;
        // 终端与新建会话均需桌面端同时开启工作区共享与远程写入（上游 `ws_bridge.rs`）。
        let can_terminal = status.share_workspaces && status.allow_remote_write;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                Button::new("tool-new-session")
                    .primary()
                    .small()
                    .w_full()
                    .icon(IconName::Plus)
                    .label("新建会话")
                    .disabled(!can_terminal)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.push_tool(
                            |peer_id, workspace| Route::Chat {
                                peer_id,
                                chat: ChatTarget::New { workspace },
                            },
                            cx,
                        )
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(tool_button(
                        "files",
                        IconName::Folder,
                        "文件",
                        status.share_workspaces,
                        cx,
                        |peer_id, workspace| Route::Files {
                            peer_id,
                            workspace,
                            path: None,
                        },
                    ))
                    .child(tool_button(
                        "search",
                        IconName::Search,
                        "搜索",
                        status.share_workspaces,
                        cx,
                        |peer_id, workspace| Route::Search { peer_id, workspace },
                    ))
                    .child(tool_button(
                        "git",
                        IconName::Github,
                        "Git",
                        status.share_workspaces,
                        cx,
                        |peer_id, workspace| Route::Git { peer_id, workspace },
                    ))
                    .child(tool_button(
                        "terminal",
                        IconName::SquareTerminal,
                        "终端",
                        can_terminal,
                        cx,
                        |peer_id, workspace| Route::Terminal { peer_id, workspace },
                    )),
            )
            .into_any_element()
    }

    pub(super) fn live_list(&self, loaded: &Loaded, cx: &mut Context<Self>) -> AnyElement {
        let status = &loaded.status;
        if !status.mobile_web_enabled {
            return empty_hint("桌面端未开启「移动端 Web 控制端点」，看不到实时会话。", cx);
        }
        if loaded.live.is_empty() {
            return empty_hint("当前桌面端没有打开的会话", cx);
        }
        let theme = cx.theme().clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .children(loaded.live.iter().map(|session| {
                let session_id = session.session_id.clone();
                let workspace = session.workspace.clone();
                let title = (!session.title.is_empty()).then_some(session.title.clone());
                let mut pills = vec![pill(
                    slot_label(&session.slot),
                    if session.slot == "foreground" {
                        theme.info
                    } else {
                        theme.muted_foreground
                    },
                )];
                if session.running {
                    pills.push(pill("运行中", theme.success));
                }
                if session.pending_count > 0 {
                    pills.push(pill(
                        format!("待审批 {}", session.pending_count),
                        theme.warning,
                    ));
                }
                let sub = if session.model.is_empty() {
                    session.workspace.clone()
                } else {
                    format!("{} · {}", session.model, session.workspace)
                };
                let readonly = session.readonly || session.slot == "remote";
                session_row(
                    keyed("live", session_id.clone()),
                    title.clone().unwrap_or_else(|| session_id.clone()),
                    sub,
                    pills,
                    cx,
                    move |this, _, _, cx| {
                        cx.emit(Nav::Push(Route::Chat {
                            peer_id: this.peer_id.clone(),
                            chat: ChatTarget::Live {
                                workspace: Some(workspace.clone()),
                                session_id: session_id.clone(),
                                title: title.clone(),
                                readonly,
                            },
                        }));
                    },
                )
            }))
            .into_any_element()
    }

    pub(super) fn history_list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.history_loading && self.history.is_empty() {
            return loading_row("正在读取历史会话…", cx);
        }
        if self.history.is_empty() {
            return empty_hint("这个工作区还没有历史会话", cx);
        }
        let theme = cx.theme().clone();
        let has_more = self.history_has_more;
        let loading_more = self.history_loading;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .children(self.history.iter().map(|session| {
                let session_id = thread_id_text(&session.session_id);
                let title = session
                    .title
                    .clone()
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| short_id(&session_id));
                let started = session.started_at.timestamp();
                let sub = if session.model.is_empty() {
                    format!(
                        "{} 条消息 · {}",
                        session.message_count,
                        relative_time(started)
                    )
                } else {
                    format!(
                        "{} · {} 条消息 · {}",
                        session.model,
                        session.message_count,
                        relative_time(started)
                    )
                };
                let workspace = self.active_workspace.clone();
                let display_title = session.title.clone().filter(|t| !t.is_empty());
                session_row(
                    keyed("history", session_id.clone()),
                    title,
                    sub,
                    vec![pill("历史", theme.muted_foreground)],
                    cx,
                    move |this, _, _, cx| {
                        cx.emit(Nav::Push(Route::Chat {
                            peer_id: this.peer_id.clone(),
                            chat: ChatTarget::History {
                                workspace: workspace.clone(),
                                session_id: session_id.clone(),
                                title: display_title.clone(),
                            },
                        }));
                    },
                )
            }))
            // 服务端没有总数：上一批拉满一页就给「加载更多」。
            .when(has_more, |d| {
                d.child(
                    Button::new("history-more")
                        .outline()
                        .small()
                        .disabled(loading_more)
                        .loading(loading_more)
                        .label(if loading_more {
                            "加载中…"
                        } else {
                            "加载更多历史会话"
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.load_history_more(cx))),
                )
            })
            .into_any_element()
    }
}

/// 工作区工具按钮；`enabled` 为 false 时置灰（例如桌面端未共享工作区）。
fn tool_button(
    key: &'static str,
    icon: IconName,
    label: &'static str,
    enabled: bool,
    cx: &mut Context<PeerDetailView>,
    make: fn(String, String) -> Route,
) -> AnyElement {
    div()
        .flex_1()
        .child(
            Button::new(key)
                .outline()
                .small()
                .w_full()
                .icon(icon)
                .label(label)
                .disabled(!enabled)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if enabled {
                        this.push_tool(make, cx);
                    }
                })),
        )
        .into_any_element()
}

/// 会话卡片行：标题 + 副标题 + 标签，整行可点。
fn session_row(
    id: ElementId,
    title: String,
    sub: String,
    pills: Vec<AnyElement>,
    cx: &mut Context<PeerDetailView>,
    on_click: impl Fn(&mut PeerDetailView, &gpui::ClickEvent, &mut Window, &mut Context<PeerDetailView>)
    + 'static,
) -> AnyElement {
    let theme = cx.theme().clone();
    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .gap_3()
        .p_3()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(theme.sidebar)
        .cursor_pointer()
        .hover(|style| style.bg(theme.accent))
        .on_click(cx.listener(on_click))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_sm().font_semibold().truncate().child(title))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(sub),
                )
                .when(!pills.is_empty(), |d| {
                    d.child(div().flex().flex_row().flex_wrap().gap_1().children(pills))
                }),
        )
        .child(
            Icon::new(IconName::ChevronRight)
                .small()
                .text_color(theme.muted_foreground),
        )
        .into_any_element()
}

/// 没有标题的历史会话用 id 的前 8 位代替。
fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}
