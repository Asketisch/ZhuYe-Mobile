//! 轻提示浮层渲染：避开底部安全区并自动消失（见 `AppState::toast`）。

use gpui::{AnyElement, Context, Entity, div, prelude::*, px};
use gpui_kit::component::{Icon, IconName, Sizable};

use crate::state::{AppState, Toast, ToastLevel};
use crate::theme;

pub(super) fn render_toasts(
    app: &Entity<AppState>,
    safe_bottom: f32,
    cx: &mut Context<super::AppShell>,
) -> AnyElement {
    let toasts = app.read(cx).toasts.clone();
    div()
        .absolute()
        .bottom(px(safe_bottom + 20.0))
        .left_4()
        .right_4()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .children(toasts.iter().map(toast_view))
        .into_any_element()
}

fn toast_view(toast: &Toast) -> AnyElement {
    let p = theme::palette();
    let (color, icon) = match toast.level {
        ToastLevel::Info => (p.info, IconName::Info),
        ToastLevel::Success => (p.ok, IconName::CircleCheck),
        ToastLevel::Error => (p.danger, IconName::CircleAlert),
    };
    div()
        .max_w_full()
        .overflow_hidden()
        .flex()
        .items_stretch()
        .rounded(px(14.0))
        .border_1()
        .border_color(color.opacity(0.36))
        .bg(p.surface_2)
        .text_color(p.fg)
        .shadow_md()
        .child(div().w(px(3.0)).flex_none().bg(color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(9.0))
                .px(px(12.0))
                .py(px(10.0))
                .child(
                    div()
                        .w(px(22.0))
                        .h(px(22.0))
                        .flex_none()
                        .rounded(px(7.0))
                        .bg(color.opacity(0.14))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(icon).xsmall().flex_none().text_color(color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .child(toast.message.clone()),
                ),
        )
        .into_any_element()
}
