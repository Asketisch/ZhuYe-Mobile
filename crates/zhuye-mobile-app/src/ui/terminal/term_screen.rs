//! 终端页面的拼装：一体式单层顶栏、断线提示条、凹陷自绘网格、浮层回底胶囊与输入栏。
//!
//! 网格的行列数在布局阶段按实际区域算出；与当前尺寸不同时就同步到 VT 并通知桌面端 resize。

use gpui::{AnyElement, Context, MouseButton, ScrollEvent, canvas, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Icon, IconName, Sizable, StyledExt};

use super::input_bar::{self, Key};
use super::palette::Palette;
use super::term_render;
use super::term_view::{Link, TerminalView};
use crate::state::Nav;
use crate::theme;
use crate::ui::{header_bar, status_dot};

/// 断线提示文案长度限制，避免撑破窄屏。
fn status_text(reason: &str) -> String {
    let mut chars = reason.char_indices();
    match chars.nth(36) {
        Some((cut, _)) => format!("{}…", &reason[..cut]),
        None => reason.to_owned(),
    }
}

pub(super) fn render(view: &TerminalView, cx: &mut Context<TerminalView>) -> AnyElement {
    let p = theme::palette();
    let palette = Palette::warm_graphite();
    let metrics = view.metrics.clone();
    let vt = view.vt.clone();
    let sender = view.sender.clone();
    let this = cx.weak_entity();
    let (paint_metrics, paint_vt) = (metrics.clone(), vt.clone());
    let (size, scrollback_lines) = {
        let vt_ref = vt.borrow();
        (vt_ref.size(), vt_ref.display_offset())
    };
    let closed_reason = match &view.link {
        Link::Closed(reason) => Some(status_text(reason)),
        _ => None,
    };
    let (dot_color, meta_text) = match &view.link {
        Link::Connecting => (p.info, "连接中".to_owned()),
        Link::Open => (p.ok, format!("{}×{}", size.cols, size.rows)),
        Link::Closed(_) => (p.warn, "已断开".to_owned()),
    };
    let ws_label = view.workspace_label().to_owned();
    let font_label = format!("{:.0}", view.font_size.round());

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(p.term_bg)
        .child(
            header_bar()
                .child(
                    Button::new("term-back")
                        .ghost()
                        .small()
                        .icon(IconName::ArrowLeft)
                        .accessibility_label("返回")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::Pop))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .min_w_0()
                                .text_sm()
                                .font_semibold()
                                .text_color(p.fg)
                                .truncate()
                                .child(ws_label),
                        )
                        .child(status_dot(dot_color, 7.0))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.0))
                                .text_color(p.fg_4)
                                .child(meta_text),
                        ),
                )
                .child(
                    div()
                        .id("term-zoom-out")
                        .flex_none()
                        .h(px(28.0))
                        .px(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .text_xs()
                        .text_color(p.fg_2)
                        .cursor_pointer()
                        .hover(|s| s.bg(p.fill))
                        .on_click(cx.listener(|this, _, _, cx| this.zoom(-1.0, cx)))
                        .child("A-"),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(10.0))
                        .text_color(p.fg_4)
                        .child(font_label),
                )
                .child(
                    div()
                        .id("term-zoom-in")
                        .flex_none()
                        .h(px(28.0))
                        .px(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .text_xs()
                        .text_color(p.fg_2)
                        .cursor_pointer()
                        .hover(|s| s.bg(p.fill))
                        .on_click(cx.listener(|this, _, _, cx| this.zoom(1.0, cx)))
                        .child("A+"),
                )
                .child(
                    Button::new("term-copy-header")
                        .ghost()
                        .small()
                        .icon(IconName::Copy)
                        .accessibility_label("复制可见区域")
                        .on_click(cx.listener(|this, _, _, cx| this.send_key(Key::CopyScreen, cx))),
                ),
        )
        .when_some(closed_reason, |d, reason| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py(px(6.0))
                    .bg(p.warn.opacity(0.10))
                    .border_b_1()
                    .border_color(p.warn.opacity(0.28))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.warn)
                            .truncate()
                            .child(format!("连接已结束：{reason}")),
                    )
                    .child(input_bar::reconnect_button(cx)),
            )
        })
        .child(
            div()
                .id("terminal-canvas")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(p.term_bg)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.focus_input(window, cx)),
                )
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.on_scroll(ev, cx)))
                // 画布要撑满容器，否则拿到的边界只有一行高。
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            if let Some(size) = term_render::fit(bounds.size, &metrics)
                                && vt.borrow_mut().resize(size)
                            {
                                if let Some(sender) = sender.borrow().as_ref()
                                    && let Err(e) =
                                        sender.resize(size.cols as u16, size.rows as u16)
                                {
                                    log::warn!("终端 resize 失败：{e}");
                                }
                                // 顶栏里的行列数要跟着变。
                                let _ = this.update(cx, |_, cx| cx.notify());
                            }
                        },
                        move |bounds, _, window, cx| {
                            term_render::paint(
                                &paint_vt.borrow(),
                                bounds,
                                &paint_metrics,
                                &palette,
                                window,
                                cx,
                            );
                        },
                    )
                    .size_full(),
                )
                .when(scrollback_lines > 0, |d| {
                    d.child(
                        div()
                            .id("term-scroll-bottom")
                            .absolute()
                            .bottom(px(12.0))
                            .right(px(12.0))
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded_full()
                            .border_1()
                            .border_color(p.accent_line)
                            .bg(p.surface_2.opacity(0.95))
                            .shadow_md()
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .text_color(p.accent)
                            .on_click(cx.listener(|this, _, _, cx| this.scroll_to_bottom(cx)))
                            .child(Icon::new(IconName::ArrowDown).small().text_color(p.accent))
                            .child(format!("已回看 {scrollback_lines} 行 · 回到底部")),
                    )
                }),
        )
        .child(input_bar::render(view, cx))
        .into_any_element()
}
