//! 移动端轻量动效原语（零额外依赖、遵循 `warnings = deny` 与低功耗原则）。
//!
//! 对齐桌面端 `ui/motion/` 与 affectUI 视觉节奏：
//! 提供缓动函数、错峰延迟、对角像素波纹权重、脉冲状态点、骨架扫光块与红绿增删比例条。

use gpui::{AnyElement, Hsla, div, prelude::*, px};

use crate::theme;

/// affectUI 风格默认减速曲线（近似 `cubic-bezier(0.22, 1, 0.36, 1)`）。
#[inline]
pub fn ease_out_quart(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(4)
}

/// 轻快微回弹曲线（近似 `cubic-bezier(0.34, 1.56, 0.64, 1)`，仅限小徽标与确认态）。
#[inline]
pub fn ease_spring_pop(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    const C1: f32 = 1.70158;
    const C3: f32 = C1 + 1.0;
    1.0 + C3 * (x - 1.0).powi(3) + C1 * (x - 1.0).powi(2)
}

/// 错峰入场延迟（毫秒），带上限避免长列表尾部等待过久。
#[inline]
pub fn stagger_delay_ms(index: usize, step_ms: u64, max_ms: u64) -> u64 {
    (index as u64).saturating_mul(step_ms).min(max_ms)
}

/// 3×3 像素矩阵对角波纹亮度权重 `[0.22, 1.0]`。
#[inline]
pub fn twinkle_cell_alpha(row: usize, col: usize, phase: f32) -> f32 {
    let diag = (row + col) as f32 / 4.0;
    let wave = ((phase - diag * 0.55) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
    0.22 + 0.78 * wave
}

/// 格式化紧凑耗时标签（`< 1000ms` 显示 `ms`，否则保留 1 位小数秒）。
pub fn format_elapsed_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

/// 带外圈柔和光晕槽位的状态指示点（`active == true` 时附加柔光外环，尺寸恒定不引起抖动）。
pub fn pulse_status_dot(color: Hsla, size: f32, active: bool) -> AnyElement {
    let slot = size + 4.0;
    let core = div().w(px(size)).h(px(size)).rounded_full().bg(color);
    div()
        .w(px(slot))
        .h(px(slot))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .when(active, |d| d.bg(color.opacity(0.24)))
        .child(core)
        .into_any_element()
}

/// 紧凑 3×3 像素矩阵微徽记（复刻 affectUI Agent 工作态标记，零位图与低能耗）。
pub fn pixel_twinkle_mark(cell_size: f32, gap: f32, color: Hsla, active: bool) -> AnyElement {
    let total = cell_size * 3.0 + gap * 2.0;
    let mut grid = div()
        .w(px(total))
        .h(px(total))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(gap));
    for row in 0..3 {
        let mut line = div().flex().gap(px(gap));
        for col in 0..3 {
            let alpha = if active {
                twinkle_cell_alpha(row, col, 0.30)
            } else {
                0.42
            };
            line = line.child(
                div()
                    .w(px(cell_size))
                    .h(px(cell_size))
                    .rounded(px(0.8))
                    .bg(color.opacity(alpha)),
            );
        }
        grid = grid.child(line);
    }
    grid.into_any_element()
}

/// 移动端卡片级骨架占位块（Warm Graphite 柔和阶梯表面，替代单调纯文字加载提示）。
pub fn skeleton_card(rows: usize) -> AnyElement {
    let p = theme::palette();
    let mut box_el = div()
        .w_full()
        .rounded(px(theme::CARD_RADIUS))
        .border_1()
        .border_color(p.line_subtle)
        .bg(p.surface)
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(10.0));
    for i in 0..rows.max(1) {
        let widths = [0.42_f32, 0.86_f32, 0.68_f32];
        let ratio = widths[i % widths.len()];
        box_el = box_el.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .w(gpui::relative(ratio))
                        .h(px(12.0))
                        .rounded(px(6.0))
                        .bg(p.surface_3),
                )
                .child(
                    div()
                        .w(gpui::relative((ratio + 0.14).min(0.96)))
                        .h(px(9.0))
                        .rounded(px(5.0))
                        .bg(p.surface_2),
                ),
        );
    }
    box_el.into_any_element()
}

/// 计算增删比例条的 `(add_w, del_w)` 像素宽度，保证非负、有限且两者之和不超过 `width`。
pub(super) fn diff_ratio_widths(added: u64, removed: u64, width: f32) -> (f32, f32) {
    let total = added.saturating_add(removed);
    if total == 0 || !width.is_finite() || width <= 0.0 {
        return (0.0, 0.0);
    }
    let min_seg = 2.0_f32.min(width * 0.5);
    let min_add = if added > 0 { min_seg } else { 0.0 };
    let min_del = if removed > 0 { min_seg } else { 0.0 };
    let raw_add = (added as f64 / total as f64) as f32 * width;
    let add_w = raw_add.clamp(min_add, (width - min_del).max(min_add));
    let del_w = (width - add_w).max(0.0);
    (add_w, del_w)
}

/// 迷你红绿增删比例条（灵感源自 affectUI Diff Timeline）。
pub fn diff_ratio_bar(added: u64, removed: u64, width: f32, height: f32) -> AnyElement {
    let p = theme::palette();
    let (add_w, del_w) = diff_ratio_widths(added, removed, width);
    if add_w == 0.0 && del_w == 0.0 {
        return div().into_any_element();
    }
    div()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .rounded_full()
        .bg(p.surface_2)
        .overflow_hidden()
        .flex()
        .child(div().h_full().w(px(add_w)).bg(p.diff_add))
        .child(div().h_full().w(px(del_w)).bg(p.diff_del))
        .into_any_element()
}

#[cfg(test)]
#[path = "motion_tests.rs"]
mod tests;
