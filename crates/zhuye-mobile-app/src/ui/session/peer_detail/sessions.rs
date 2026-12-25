//! 设备详情页的实时会话与历史会话分组列表（自 `sections.rs` 拆分，保持单文件 ≤ 500 行）。

use gpui::{AnyElement, Context, ElementId, Hsla, Window, div, prelude::*, px};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable, Icon, IconName, Sizable, StyledExt};

use crate::state::{ChatTarget, Nav, Route};
use crate::theme;
use crate::ui::{
    empty_hint, grouped_card, hairline_divider, keyed, pill, relative_time, slot_label,
    thread_id_text,
};

use super::{Loaded, PeerDetailView};

impl PeerDetailView {
    pub(super) fn live_list(&self, loaded: &Loaded, cx: &mut Context<Self>) -> AnyElement {
        let status = &loaded.status;
        if !status.mobile_web_enabled {
            return empty_hint("桌面端未开启「移动端 Web 控制端点」，看不到实时会话。", cx);
        }
        if loaded.live.is_empty() {
            return empty_hint("当前桌面端没有打开的会话", cx);
        }
        let p = theme::palette();
        let mut list = grouped_card();
        for (idx, session) in loaded.live.iter().enumerate() {
            if idx > 0 {
                list = list.child(hairline_divider());
            }
            let session_id = session.session_id.clone();
            let workspace = session.workspace.clone();
            let title = (!session.title.is_empty()).then_some(session.title.clone());
            let mut pills = vec![pill(
                slot_label(&session.slot),
                if session.slot == "foreground" {
                    p.info
                } else {
                    p.fg_3
                },
            )];
            if session.running {
                pills.push(pill("运行中", p.ok));
            }
            if session.pending_count > 0 {
                pills.push(pill(format!("待审批 {}", session.pending_count), p.warn));
            }
            let dot = if session.pending_count > 0 {
                p.warn
            } else if session.running {
                p.ok
            } else if session.slot == "foreground" {
                p.info
            } else {
                p.fg_4
            };
            let sub = if session.model.is_empty() {
                session.workspace.clone()
            } else {
                format!("{} · {}", session.model, session.workspace)
            };
            // 桌面端会把 `!allow_remote_write` 也折叠进 `session.readonly`；
            // 这里只将 `slot == "remote"` 视为非流式远端镜像只读会话，让普通会话在只读模式下仍能连接 WS 实时流。
            let readonly = is_remote_readonly(&session.slot);
            list = list.child(session_row(
                keyed("live", session_id.clone()),
                title.clone().unwrap_or_else(|| session_id.clone()),
                sub,
                Some(dot),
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
            ));
        }
        list.into_any_element()
    }

    pub(super) fn history_list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.history_loading && self.history.is_empty() {
            return crate::ui::motion::skeleton_card(3);
        }
        if self.history.is_empty() {
            return empty_hint("这个工作区还没有历史会话", cx);
        }
        let has_more = self.history_has_more;
        let loading_more = self.history_loading;
        let mut list = grouped_card();
        for (idx, session) in self.history.iter().enumerate() {
            if idx > 0 {
                list = list.child(hairline_divider());
            }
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
            list = list.child(session_row(
                keyed("history", session_id.clone()),
                title,
                sub,
                None,
                Vec::new(),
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
            ));
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(list)
            // 服务端没有总数：上一批拉满一页就给「加载更多」。
            .when(has_more, |d| {
                d.child(
                    Button::new("history-more")
                        .outline()
                        .small()
                        .w_full()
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

/// 分组容器内的会话行：可选状态点 + 标题 + 副标题 + 标签，整行可点。
fn session_row(
    id: ElementId,
    title: String,
    sub: String,
    dot: Option<Hsla>,
    pills: Vec<AnyElement>,
    cx: &mut Context<PeerDetailView>,
    on_click: impl Fn(&mut PeerDetailView, &gpui::ClickEvent, &mut Window, &mut Context<PeerDetailView>)
    + 'static,
) -> AnyElement {
    let p = theme::palette();
    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(12.0))
        .cursor_pointer()
        .hover(|style| style.bg(p.surface_2))
        .on_click(cx.listener(on_click))
        .when_some(dot, |d, color| {
            let active = color == p.ok || color == p.warn;
            d.child(crate::ui::motion::pulse_status_dot(color, 7.0, active))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(p.fg)
                        .truncate()
                        .child(title),
                )
                .child(div().text_xs().text_color(p.fg_4).truncate().child(sub))
                .when(!pills.is_empty(), |d| {
                    d.child(
                        div()
                            .pt(px(2.0))
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(5.0))
                            .children(pills),
                    )
                }),
        )
        .child(
            Icon::new(IconName::ChevronRight)
                .small()
                .flex_none()
                .text_color(p.fg_4),
        )
        .into_any_element()
}

/// 没有标题的历史会话用 id 的前 8 位代替。
fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

/// 仅桌面端远端镜像槽位（`slot == "remote"`）视为非流式只读会话。
pub(super) fn is_remote_readonly(slot: &str) -> bool {
    slot == "remote"
}
