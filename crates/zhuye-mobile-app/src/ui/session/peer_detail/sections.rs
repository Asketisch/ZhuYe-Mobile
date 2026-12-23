//! 设备详情页的顶部区块：设备信息、工作区切换与 4 格快捷工具（会话列表见 [`super::sessions`]）。

use gpui::{AnyElement, App, Context, Hsla, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt};

use crate::state::{ChatTarget, Route};
use crate::theme::{self, CARD_RADIUS};
use crate::ui::{card, empty_hint, icon_tile, keyed, pill, status_dot};

use super::{Loaded, PeerDetailView};

impl PeerDetailView {
    pub(super) fn header(&self, loaded: &Loaded, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette();
        let mono = cx.theme().mono_font_family.clone();
        let status = &loaded.status;
        let (host, dns) = match &loaded.bootstrap {
            Some(boot) => (boot.host_name.clone(), boot.dns_name.clone()),
            None => (self.peer_label(cx), String::new()),
        };
        let mut pills: Vec<AnyElement> = Vec::new();
        if !status.trust_mode.as_str().is_empty() {
            pills.push(pill(status.trust_mode.as_str(), p.fg_3));
        }
        if !status.allow_remote_write {
            pills.push(pill("只读", p.warn));
        }
        if !status.share_workspaces {
            pills.push(pill("未共享工作区", p.warn));
        }
        if !status.mobile_web_enabled {
            pills.push(pill("实时会话不可用", p.fg_4));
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
                    .gap(px(12.0))
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .child(icon_tile(
                                Icon::new(IconName::HardDrive).small(),
                                p.accent_bg,
                                p.accent,
                                44.0,
                            ))
                            .child(
                                div()
                                    .absolute()
                                    .bottom(px(-1.0))
                                    .right(px(-1.0))
                                    .p(px(2.0))
                                    .rounded_full()
                                    .bg(p.surface)
                                    .child(status_dot(p.ok, 8.0)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(p.fg)
                                    .truncate()
                                    .child(host),
                            )
                            .when(!dns.is_empty(), |d| {
                                d.child(
                                    div()
                                        .font_family(mono.clone())
                                        .text_size(px(11.5))
                                        .text_color(p.fg_4)
                                        .truncate()
                                        .child(dns),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.fg_3)
                                    .child(format!("v{}{model}", status.version)),
                            ),
                    )
                    .child(
                        Button::new("peer-refresh")
                            .ghost()
                            .small()
                            .icon(IconName::RefreshCw)
                            .accessibility_label("刷新")
                            .disabled(self.loading)
                            .loading(self.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .when(!pills.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(5.0))
                        .children(pills),
                )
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
        let p = theme::palette();
        div()
            .id("workspace-bar")
            .w_full()
            .flex()
            .flex_row()
            .gap(px(8.0))
            .overflow_x_scroll()
            .py(px(2.0))
            .children(loaded.workspaces.iter().map(|workspace| {
                let active = self.active_workspace.as_deref() == Some(workspace.path.as_str());
                let label = if workspace.label.is_empty() {
                    workspace.path.clone()
                } else {
                    workspace.label.clone()
                };
                let path = workspace.path.clone();
                div()
                    .id(keyed("workspace", path.clone()))
                    .flex_none()
                    .h(px(32.0))
                    .px(px(14.0))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(if active { p.accent_line } else { p.line_subtle })
                    .bg(if active { p.accent_bg } else { p.surface })
                    .text_xs()
                    .font_semibold()
                    .text_color(if active { p.accent } else { p.fg_2 })
                    .cursor_pointer()
                    .hover(|s| {
                        s.bg(if active { p.accent_bg } else { p.surface_2 })
                            .border_color(if active { p.accent } else { p.line })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_workspace(path.clone(), cx);
                    }))
                    .child(label)
            }))
            .into_any_element()
    }

    pub(super) fn tools(&self, loaded: &Loaded, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette();
        let status = &loaded.status;
        // 终端与新建会话均需桌面端同时开启工作区共享与远程写入（上游 `ws_bridge.rs`）。
        let can_terminal = status.share_workspaces && status.allow_remote_write;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(tool_tile(
                        "files",
                        IconName::Folder,
                        "文件",
                        p.accent,
                        status.share_workspaces,
                        cx,
                        |peer_id, workspace| Route::Files {
                            peer_id,
                            workspace,
                            path: None,
                        },
                    ))
                    .child(tool_tile(
                        "search",
                        IconName::Search,
                        "搜索",
                        p.info,
                        status.share_workspaces,
                        cx,
                        |peer_id, workspace| Route::Search { peer_id, workspace },
                    ))
                    .child(tool_tile(
                        "git",
                        IconName::Github,
                        "Git",
                        p.ok,
                        status.share_workspaces,
                        cx,
                        |peer_id, workspace| Route::Git { peer_id, workspace },
                    ))
                    .child(tool_tile(
                        "terminal",
                        IconName::SquareTerminal,
                        "终端",
                        p.warn,
                        can_terminal,
                        cx,
                        |peer_id, workspace| Route::Terminal { peer_id, workspace },
                    )),
            )
            .child(
                Button::new("tool-new-session")
                    .primary()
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
            .into_any_element()
    }
}

/// 4 等分圆角图标磁贴入口；`enabled` 为 false 时置灰。
fn tool_tile(
    key: &'static str,
    icon: IconName,
    label: &'static str,
    tint: Hsla,
    enabled: bool,
    cx: &mut Context<PeerDetailView>,
    make: fn(String, String) -> Route,
) -> AnyElement {
    let p = theme::palette();
    div()
        .id(key)
        .flex_1()
        .min_w_0()
        .py(px(12.0))
        .px(px(6.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(p.line_subtle)
        .bg(p.surface)
        .when(!enabled, |d| d.opacity(0.42))
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(p.surface_2).border_color(p.line))
                .on_click(cx.listener(move |this, _, _, cx| this.push_tool(make, cx)))
        })
        .child(icon_tile(
            Icon::new(icon).small(),
            tint.opacity(0.14),
            tint,
            34.0,
        ))
        .child(div().text_xs().text_color(p.fg_2).child(label))
        .into_any_element()
}
