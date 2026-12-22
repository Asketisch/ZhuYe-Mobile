//! 设备列表：已配对的桌面端。点进查看实时会话；可新增与移除。

use gpui::{AnyElement, Context, Entity, EventEmitter, Subscription, Window, div, prelude::*};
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
use crate::ui::{empty_hint, keyed, page, pill, scan_qr_icon};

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
        let theme = cx.theme().clone();
        let peer_id = peer.id.clone();
        let remove_id = peer.id.clone();
        let mut sub = url::Url::parse(&peer.base_url)
            .ok()
            .and_then(|u| match (u.host_str(), u.port()) {
                (Some(h), Some(p)) => Some(format!("{}:{p}", h.trim_matches(['[', ']']))),
                _ => None,
            })
            .unwrap_or_else(|| peer.host_label());
        if let Some(status) = &status {
            sub.push_str(" · ");
            sub.push_str(if status.model.is_empty() {
                &status.version
            } else {
                &status.model
            });
        }
        let auth_pill = if peer.has_token() {
            Some(pill("已保存口令", theme.success))
        } else if status
            .as_ref()
            .is_some_and(|s| s.trust_mode == TailscaleTrustMode::SameUserAuto)
        {
            Some(pill("同账号免口令", theme.success))
        } else {
            None
        };
        let pills: Vec<AnyElement> = std::iter::empty()
            .chain(auth_pill)
            .chain(
                status
                    .iter()
                    .filter(|s| !s.allow_remote_write)
                    .map(|_| pill("只读", theme.warning)),
            )
            .chain(
                status
                    .iter()
                    .filter(|s| !s.share_workspaces)
                    .map(|_| pill("未共享工作区", theme.warning)),
            )
            .collect();

        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                div()
                    .id(keyed("peer", peer_id.clone()))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_1()
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.accent))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(Nav::Push(Route::PeerDetail {
                            peer_id: peer_id.clone(),
                        }));
                    }))
                    .child(
                        div()
                            .size_9()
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
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .truncate()
                                    .child(peer.label.clone()),
                            )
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
                    ),
            )
            .child(
                Button::new(keyed("peer-remove", remove_id.clone()))
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .accessibility_label("移除设备")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.confirm_remove(&remove_id, window, cx);
                    })),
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
        let theme = cx.theme().clone();
        let items: Vec<(PeerConfig, Option<StatusInfo>)> = {
            let app = self.app.read(cx);
            app.peers
                .iter()
                .map(|peer| (peer.clone(), app.status.get(&peer.id).cloned()))
                .collect()
        };
        page("peers-page")
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("已配对的桌面端"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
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
                    ),
            )
            .when(items.is_empty(), |d| {
                d.child(empty_hint(
                    "还没有设备。\n点击「扫码」扫描桌面端二维码（鉴权自动保存，下次直接连接），或粘贴配对链接添加。",
                    cx,
                ))
            })
            .children(
                items
                    .into_iter()
                    .map(|(peer, peer_status)| self.peer_card(peer, peer_status, cx)),
            )
    }
}
