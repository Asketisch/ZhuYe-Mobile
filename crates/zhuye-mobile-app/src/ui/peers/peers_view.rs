//! 设备列表：已配对的桌面端。点进查看实时会话；可新增与移除。

use gpui::{AnyElement, Context, Entity, EventEmitter, Subscription, Window, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt, WindowExt as _,
    dialog::{DialogClose, DialogFooter},
};
use zhuye_mobile_core::{
    PeerConfig,
    protocol::{StatusInfo, TailscaleTrustMode},
};

use crate::platform;
use crate::state::{AppState, Nav, Route, ToastLevel};
use crate::theme::{self, CARD_RADIUS};
use crate::ui::{card, icon_tile, keyed, page, pill, scan_qr_icon, status_dot};

pub struct PeersView {
    app: Entity<AppState>,
    _subscription: Subscription,
}

impl PeersView {
    pub fn new(app: Entity<AppState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&app, |_, _, cx| cx.notify());
        Self {
            app,
            _subscription: subscription,
        }
    }

    fn peer_card(
        &self,
        peer: PeerConfig,
        status: Option<StatusInfo>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = theme::palette();
        let mono = cx.theme().mono_font_family.clone();
        let peer_id = peer.id.clone();
        let remove_id = peer.id.clone();
        let online = status.is_some();
        let mut sub = url::Url::parse(&peer.base_url)
            .ok()
            .and_then(|u| match (u.host_str(), u.port()) {
                (Some(h), Some(port)) => Some(format!("{}:{port}", h.trim_matches(['[', ']']))),
                _ => None,
            })
            .unwrap_or_else(|| peer.host_label());
        if let Some(status) = &status {
            let meta = if status.model.is_empty() {
                &status.version
            } else {
                &status.model
            };
            if !meta.is_empty() {
                sub.push_str(" · ");
                sub.push_str(meta);
            }
        }
        let auth_pill = if peer.has_token() {
            Some(pill("已保存口令", p.ok))
        } else if status
            .as_ref()
            .is_some_and(|s| s.trust_mode == TailscaleTrustMode::SameUserAuto)
        {
            Some(pill("同账号免口令", p.ok))
        } else {
            None
        };
        let pills: Vec<AnyElement> = std::iter::empty()
            .chain(auth_pill)
            .chain(
                status
                    .iter()
                    .filter(|s| !s.allow_remote_write)
                    .map(|_| pill("只读", p.warn)),
            )
            .chain(
                status
                    .iter()
                    .filter(|s| !s.share_workspaces)
                    .map(|_| pill("未共享工作区", p.warn)),
            )
            .collect();

        let avatar = div()
            .relative()
            .flex_none()
            .child(icon_tile(
                Icon::new(IconName::HardDrive).small(),
                if online { p.accent_bg } else { p.surface_2 },
                if online { p.accent } else { p.fg_3 },
                40.0,
            ))
            .child(
                div()
                    .absolute()
                    .bottom(px(-1.0))
                    .right(px(-1.0))
                    .p(px(2.0))
                    .rounded_full()
                    .bg(p.surface)
                    .child(status_dot(if online { p.ok } else { p.fg_4 }, 8.0)),
            );

        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(p.line_subtle)
            .bg(p.surface)
            .child(
                div()
                    .id(keyed("peer", peer_id.clone()))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .p(px(4.0))
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(p.surface_2))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(Nav::Push(Route::PeerDetail {
                            peer_id: peer_id.clone(),
                        }));
                    }))
                    .child(avatar)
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
                                    .child(peer.label.clone()),
                            )
                            .child(
                                div()
                                    .font_family(mono)
                                    .text_size(px(11.5))
                                    .text_color(p.fg_4)
                                    .truncate()
                                    .child(sub),
                            )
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
                    ),
            )
            .child(
                div().opacity(0.65).child(
                    Button::new(keyed("peer-remove", remove_id.clone()))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .accessibility_label("移除设备")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.confirm_remove(&remove_id, window, cx);
                        })),
                ),
            )
            .into_any_element()
    }

    fn onboarding_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette();
        card(cx)
            .p(px(22.0))
            .gap(px(14.0))
            .items_center()
            .child(icon_tile(
                scan_qr_icon().small(),
                p.accent_bg,
                p.accent,
                52.0,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .text_color(p.fg)
                            .child("连接你的 ZhuYe-Desktop"),
                    )
                    .child(div().text_xs().text_center().text_color(p.fg_3).child(
                        "扫描桌面端 remote-connect 二维码即可自动保存鉴权，下次直接点击进入。",
                    )),
            )
            .child(
                div()
                    .w_full()
                    .pt(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        Button::new("empty-scan")
                            .primary()
                            .w_full()
                            .icon(scan_qr_icon())
                            .label("扫码添加设备")
                            .on_click(cx.listener(|_, _, _, cx| {
                                if let Err(err) = platform::start_qr_scan() {
                                    cx.emit(Nav::error(err));
                                }
                            })),
                    )
                    .child(
                        Button::new("empty-add")
                            .outline()
                            .w_full()
                            .icon(IconName::Plus)
                            .label("粘贴链接 / 手动输入")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(Nav::Push(Route::AddPeer {
                                    prefill: None,
                                    auto_probe: false,
                                }));
                            })),
                    ),
            )
            .into_any_element()
    }

    /// 移除前确认；只删除本机记录，桌面端不受影响。
    fn confirm_remove(&mut self, peer_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(peer) = self.app.read(cx).peer(peer_id) else {
            return;
        };
        let app = self.app.downgrade();
        let peer_id = peer_id.to_owned();
        window.open_dialog(cx, move |dialog, _, _| {
            let app = app.clone();
            let peer_id = peer_id.clone();
            dialog
                .title("移除设备")
                .child(format!(
                    "从本机移除「{}」？桌面端不受影响，之后可以重新配对。",
                    peer.label
                ))
                .footer(
                    DialogFooter::new()
                        .child(
                            DialogClose::new()
                                .child(Button::new("peer-remove-cancel").label("取消")),
                        )
                        .child(
                            Button::new("peer-remove-ok")
                                .danger()
                                .label("移除")
                                .on_click(move |_, window, cx| {
                                    let _ = app.update(cx, |app, cx| {
                                        if let Err(e) = app.remove_peer(&peer_id, cx) {
                                            app.toast_error(&e, cx);
                                        } else {
                                            app.toast(ToastLevel::Success, "已移除设备", cx);
                                        }
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }
}

impl EventEmitter<Nav> for PeersView {}

impl Render for PeersView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette();
        let items: Vec<(PeerConfig, Option<StatusInfo>)> = {
            let app = self.app.read(cx);
            app.peers
                .iter()
                .map(|peer| (peer.clone(), app.status.get(&peer.id).cloned()))
                .collect()
        };
        let count = items.len();
        page("peers-page")
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().text_xs().font_semibold().text_color(p.fg_4).child(
                        if count == 0 {
                            "已配对的桌面端".to_owned()
                        } else {
                            format!("已配对的桌面端 ({count})")
                        },
                    ))
                    .when(count > 0, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    Button::new("peer-scan")
                                        .outline()
                                        .small()
                                        .icon(scan_qr_icon())
                                        .label("扫码")
                                        .on_click(cx.listener(|_, _, _, cx| {
                                            if let Err(err) = platform::start_qr_scan() {
                                                cx.emit(Nav::error(err));
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("peer-add")
                                        .primary()
                                        .small()
                                        .icon(IconName::Plus)
                                        .label("添加")
                                        .on_click(cx.listener(|_, _, _, cx| {
                                            cx.emit(Nav::Push(Route::AddPeer {
                                                prefill: None,
                                                auto_probe: false,
                                            }));
                                        })),
                                ),
                        )
                    }),
            )
            .when(count == 0, |d| d.child(self.onboarding_card(cx)))
            .children(
                items
                    .into_iter()
                    .map(|(peer, peer_status)| self.peer_card(peer, peer_status, cx)),
            )
    }
}
