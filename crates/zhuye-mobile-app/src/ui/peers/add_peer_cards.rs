//! 添加设备页的卡片与表单行渲染（自 `add_peer.rs` 拆分，保持单文件精简）。

use gpui::{AnyElement, App, Context, Entity, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt,
    input::{Input, InputState},
};
use zhuye_mobile_core::{
    PairingDraft,
    http::ProbeReport,
    pairing::{EndpointSecurity, classify_endpoint},
};

use super::AddPeerView;
use crate::theme::{self, CARD_RADIUS};
use crate::ui::{card, icon_tile, pill, scan_qr_icon, status_dot};

/// 顶部主入口：扫描桌面端二维码配对卡片。
pub(super) fn scan_hero_card(cx: &mut Context<AddPeerView>) -> AnyElement {
    let p = theme::palette();
    div()
        .id("pair-scan")
        .w_full()
        .flex()
        .items_center()
        .gap(px(12.0))
        .p(px(14.0))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(p.accent_line)
        .bg(p.accent_bg)
        .cursor_pointer()
        .hover(|s| s.border_color(p.accent))
        .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx)))
        .child(icon_tile(
            scan_qr_icon().small(),
            p.accent.opacity(0.18),
            p.accent,
            42.0,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(p.fg)
                        .child("扫描桌面端二维码"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.fg_3)
                        .child("推荐方式 · 鉴权信息自动安全保存"),
                ),
        )
        .child(
            Icon::new(IconName::ChevronRight)
                .small()
                .flex_none()
                .text_color(p.accent),
        )
        .into_any_element()
}

/// 分组表单中的单行输入（左标签 + 右无框输入框）。
pub(super) fn field_row(name: &'static str, state: &Entity<InputState>) -> AnyElement {
    let p = theme::palette();
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(6.0))
        .min_h(px(44.0))
        .child(
            div()
                .w(px(42.0))
                .flex_none()
                .text_sm()
                .text_color(p.fg_3)
                .child(name),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(state).appearance(false)),
        )
        .into_any_element()
}

/// 解析结果的摘要，保存前确认连到哪里与是否沿用已保存口令。
pub(super) fn draft_box(
    draft: &PairingDraft,
    reused_saved_token: bool,
    cx: &mut Context<AddPeerView>,
) -> AnyElement {
    let p = theme::palette();
    let mono = cx.theme().mono_font_family.clone();
    let (token_text, token_color) = if reused_saved_token {
        ("已沿用本机保存口令", p.ok)
    } else if draft.auth_token.is_some() {
        ("包含口令", p.ok)
    } else {
        ("无口令", p.fg_3)
    };
    let security = classify_endpoint(&draft.base_url);
    let security_pill = match security {
        EndpointSecurity::Https => Some(pill("HTTPS", p.ok)),
        EndpointSecurity::PlainTailnetOrLoopback => None,
        EndpointSecurity::PlainLan => Some(pill("局域网明文 HTTP", p.warn)),
        EndpointSecurity::PlainPublic => Some(pill("公网明文 HTTP", p.danger)),
    };
    let warning = match security {
        EndpointSecurity::PlainLan => {
            Some("建议优先走 Tailscale 或 HTTPS，避免局域网明文传输口令与会话。")
        }
        EndpointSecurity::PlainPublic => {
            Some("警告：公网明文 HTTP 会暴露访问口令与会话内容，请确认目标可信。")
        }
        _ => None,
    };
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(12.0))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(if security.is_plain_public() {
            p.danger.opacity(0.45)
        } else if security.is_plain_non_tailnet() {
            p.warn.opacity(0.35)
        } else {
            p.line_subtle
        })
        .bg(p.surface)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(status_dot(
                    if security.is_plain_public() {
                        p.danger
                    } else if security.is_plain_non_tailnet() {
                        p.warn
                    } else {
                        p.ok
                    },
                    8.0,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .font_family(mono)
                                .text_xs()
                                .text_color(p.fg)
                                .truncate()
                                .child(draft.base_url.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.fg_4)
                                        .child(draft.host_label.clone()),
                                )
                                .child(pill(token_text, token_color))
                                .children(security_pill),
                        ),
                )
                .when(reused_saved_token, |d| {
                    d.child(
                        Button::new("pair-clear-saved-token")
                            .ghost()
                            .xsmall()
                            .label("清除旧口令")
                            .on_click(cx.listener(|this, _, _, cx| this.clear_saved_token(cx))),
                    )
                }),
        )
        .when_some(warning, |d, text| {
            d.child(
                div()
                    .text_xs()
                    .text_color(if security.is_plain_public() {
                        p.danger
                    } else {
                        p.warn
                    })
                    .child(text),
            )
        })
        .into_any_element()
}

/// 探测成功报告卡片。
pub(super) fn report_box(report: &ProbeReport, cx: &App) -> AnyElement {
    let p = theme::palette();
    let status = &report.status;
    let host = report
        .bootstrap
        .as_ref()
        .map(|boot| boot.host_name.as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("桌面端可达");
    let trust = status.trust_mode.as_str();
    let mut pills = vec![
        pill(format!("v{}", status.version), p.fg_3),
        pill(format!("{} ms", report.latency_ms), p.info),
    ];
    if !trust.is_empty() {
        pills.push(pill(trust.to_owned(), p.fg_3));
    }
    if !status.share_workspaces {
        pills.push(pill("未共享工作区", p.warn));
    }
    pills.push(if status.share_workspaces && status.allow_remote_write {
        pill("可写入", p.ok)
    } else {
        pill("只读", p.warn)
    });
    card(cx)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(status_dot(p.ok, 8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .font_semibold()
                        .text_color(p.fg)
                        .truncate()
                        .child(host.to_owned()),
                ),
        )
        .when(!status.model.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(p.fg_3)
                    .child(format!("模型：{}", status.model)),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(5.0))
                .children(pills),
        )
        .into_any_element()
}
