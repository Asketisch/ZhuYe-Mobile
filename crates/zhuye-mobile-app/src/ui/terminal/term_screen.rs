//! 终端页面的拼装：状态栏、自绘网格、输入栏。
//!
//! 网格的行列数在布局阶段按实际区域算出；与当前尺寸不同时就同步到 VT 并通知桌面端 resize。

use gpui::{AnyElement, Context, ScrollEvent, canvas, div, prelude::*};
use gpui_kit::component::ActiveTheme;

use super::input_bar;
use super::term_render::{self, Palette};
use super::term_view::{Link, TerminalView};
use crate::ui::pill;

/// 终端状态栏断开标签的最大字符数，防止长报错文本把「重新连接」推出窄屏。
fn status_pill_text(reason: &str) -> String {
    let mut chars = reason.char_indices();
    match chars.nth(24) {
        Some((cut, _)) => format!("{}…", &reason[..cut]),
        None => reason.to_owned(),
    }
}

pub(super) fn render(view: &TerminalView, cx: &mut Context<TerminalView>) -> AnyElement {
    let theme = cx.theme().clone();
    let palette = Palette {
        fg: theme.foreground,
        bg: theme.background,
    };
    let metrics = view.metrics.clone();
    let vt = view.vt.clone();
    let sender = view.sender.clone();
    let this = cx.weak_entity();
    // 两个绘制回调各拿一份克隆：布局回调负责尺寸，绘制回调负责画。
    let (paint_metrics, paint_vt) = (metrics.clone(), vt.clone());
    let closed = matches!(view.link, Link::Closed(_));
    let status = match &view.link {
        Link::Connecting => pill("连接中…", theme.muted_foreground),
        Link::Open => {
            let size = vt.borrow().size();
            pill(
                format!("{}×{}", size.cols, size.rows),
                theme.muted_foreground,
            )
        }
        Link::Closed(reason) => pill(status_pill_text(reason), theme.warning),
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.background)
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1p5()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .min_w_0()
                        .flex_shrink(1.0)
                        .overflow_hidden()
                        .child(status),
                )
                .child(div().flex_1())
                .when(closed, |d| {
                    d.child(div().flex_none().child(input_bar::reconnect_button(cx)))
                }),
        )
        .child(
            div()
                .id("terminal-canvas")
                .flex_1()
                .min_h_0()
                .w_full()
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.on_scroll(ev, cx)))
                // 画布要撑满容器，否则拿到的边界只有一行高。
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            let size = term_render::fit(bounds.size, &metrics);
                            if vt.borrow_mut().resize(size) {
                                if let Some(sender) = sender.borrow().as_ref() {
                                    if let Err(e) =
                                        sender.resize(size.cols as u16, size.rows as u16)
                                    {
                                        log::warn!("终端 resize 失败：{e}");
                                    }
                                }
                                // 状态栏里的行列数要跟着变。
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
                ),
        )
        .child(input_bar::render(view, cx))
        .into_any_element()
}
