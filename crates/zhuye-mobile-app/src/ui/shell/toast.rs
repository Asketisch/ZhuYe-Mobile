//! 轻提示浮层渲染：避开底部安全区并自动消失（见 `AppState::toast`）。

use gpui::{AnyElement, Context, Entity, div, prelude::*, px};
use gpui_kit::component::{Icon, IconName, Sizable, StyledExt, Theme};

use crate::state::{AppState, Toast, ToastLevel};

pub(super) fn render_toasts(
    app: &Entity<AppState>,
    safe_bottom: f32,
    theme: &Theme,
    cx: &mut Context<super::AppShell>,
) -> AnyElement {
    let toasts = app.read(cx).toasts.clone();
    div()
        .absolute()
        .bottom(px(safe_bottom + 24.0))
        .left_4()
        .right_4()
        .flex()
        .flex_col()
        .gap_2()
        .children(toasts.iter().map(|toast| toast_view(toast, theme)))
        .into_any_element()
}

fn toast_view(toast: &Toast, theme: &Theme) -> AnyElement {
    let (color, text, icon) = match toast.level {
        ToastLevel::Info => (theme.info, "信息", IconName::Info),
        ToastLevel::Success => (theme.success, "成功", IconName::CircleCheck),
        ToastLevel::Error => (theme.danger, "出错", IconName::CircleAlert),
    };
    div()
        .w_full()
        .flex()
        .items_start()
        .gap_2()
        .p_3()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(color)
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .shadow_md()
        .child(Icon::new(icon).small().text_color(color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(color)
                        .child(text),
                )
                .child(div().text_sm().child(toast.message.clone())),
        )
        .into_any_element()
}
