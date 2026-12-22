//! 共用小部件与格式化工具：页面容器、卡片、标签、提示块、等宽文本与相对时间。

use gpui::{AnyElement, App, Div, ElementId, Hsla, SharedString, Stateful, div, prelude::*, px};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, StyledExt};

use crate::theme::{self, CARD_RADIUS, HEADER_H, PAGE_PAD_X, TILE_RADIUS};

/// 页面外层：可滚动、带统一水平边距的纵向容器。`id` 需在窗口内唯一（同一时刻只渲染栈顶一屏）。
pub fn page(id: &'static str) -> Stateful<Div> {
    let p = theme::palette();
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .px(px(PAGE_PAD_X))
        .py(px(14.0))
        .flex()
        .flex_col()
        .gap_3()
        .bg(p.bg)
}

/// 单层统一顶栏容器（48px 高，`#232322` 背景 + 底部细分隔线）。
pub fn header_bar() -> Div {
    let p = theme::palette();
    div()
        .w_full()
        .h(px(HEADER_H))
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .bg(p.bg_2)
        .border_b_1()
        .border_color(p.line_subtle)
}

/// 卡片容器（Warm Graphite 抬升层 + 细描边）。
pub fn card(_cx: &App) -> Div {
    let p = theme::palette();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .p(px(14.0))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(p.line_subtle)
        .bg(p.surface)
}

/// 无内边距的分组列表容器，内部子行用 [`hairline_divider`] 分隔。
pub fn grouped_card() -> Div {
    let p = theme::palette();
    div()
        .w_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(p.line_subtle)
        .bg(p.surface)
}

/// 卡片内部 1px 细分隔线。
pub fn hairline_divider() -> AnyElement {
    let p = theme::palette();
    div()
        .w_full()
        .h(px(1.0))
        .flex_none()
        .bg(p.line_subtle)
        .into_any_element()
}

/// 凹陷代码 / 终端 / Diff 表面容器。
pub fn code_surface() -> Div {
    let p = theme::palette();
    div()
        .w_full()
        .min_w_0()
        .rounded(px(10.0))
        .border_1()
        .border_color(p.term_line)
        .bg(p.term_bg)
}

/// 圆形状态圆点。
pub fn status_dot(color: Hsla, size: f32) -> AnyElement {
    div()
        .w(px(size))
        .h(px(size))
        .flex_none()
        .rounded_full()
        .bg(color)
        .into_any_element()
}

/// 圆角图标磁贴（设备头像、工作区快捷入口等）。
pub fn icon_tile(icon: Icon, bg: Hsla, fg: Hsla, size: f32) -> AnyElement {
    div()
        .w(px(size))
        .h(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(TILE_RADIUS))
        .bg(bg)
        .text_color(fg)
        .child(icon)
        .into_any_element()
}

/// 带字符串键的元素 id。`ElementId` 不接受 `(&str, String)`，但接受 `(ElementId, SharedString)`。
pub fn keyed(prefix: &'static str, key: impl Into<SharedString>) -> ElementId {
    (ElementId::from(prefix), key.into()).into()
}

/// 小节标题（克制的 12px 暖灰标签）。
pub fn section_title(text: impl Into<SharedString>, _cx: &App) -> AnyElement {
    let p = theme::palette();
    div()
        .mt_1()
        .px(px(2.0))
        .text_xs()
        .font_semibold()
        .text_color(p.fg_4)
        .child(text.into())
        .into_any_element()
}

/// 扫码按钮图标（随 `platform::AppAssets` 额外嵌入，不在组件默认图标集中）。
pub fn scan_qr_icon() -> Icon {
    Icon::empty().path(gpui_kit::assets::IconName::ScanQrCode.path())
}

/// 柔和彩色胶囊标签（状态、槽位、鉴权状态等），去边框更轻盈。
pub fn pill(text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div()
        .px_2()
        .py_0p5()
        .rounded_full()
        .flex_none()
        .text_size(px(11.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .whitespace_nowrap()
        .bg(color.opacity(0.14))
        .text_color(color)
        .child(text.into())
        .into_any_element()
}

/// 错误提示块（浅红底 + 细红边 + 左侧图标）。
pub fn error_box(message: impl Into<SharedString>, _cx: &App) -> AnyElement {
    let p = theme::palette();
    div()
        .w_full()
        .flex()
        .items_start()
        .gap_2()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(p.danger.opacity(0.45))
        .bg(p.danger.opacity(0.10))
        .text_sm()
        .text_color(p.danger)
        .child(Icon::new(IconName::CircleAlert).small())
        .child(div().flex_1().min_w_0().child(message.into()))
        .into_any_element()
}

/// 轻盈克制的居中空状态提示。
pub fn empty_hint(text: impl Into<SharedString>, _cx: &App) -> AnyElement {
    let p = theme::palette();
    div()
        .w_full()
        .py(px(28.0))
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .text_sm()
        .text_color(p.fg_4)
        .child(
            div()
                .w(px(36.0))
                .h(px(36.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(p.surface_2)
                .text_color(p.fg_4)
                .child(Icon::new(IconName::Inbox).small()),
        )
        .child(div().px_4().text_center().child(text.into()))
        .into_any_element()
}

/// 加载中：转圈 + 文本。
pub fn loading_row(text: impl Into<SharedString>, _cx: &App) -> AnyElement {
    let p = theme::palette();
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .py_2()
        .text_sm()
        .text_color(p.fg_3)
        .child(Spinner::new().small())
        .child(div().child(text.into()))
        .into_any_element()
}

/// 等宽文本块（参数、输出、源码）。
pub fn mono_block(text: impl Into<SharedString>, cx: &App) -> Div {
    let p = theme::palette();
    div()
        .w_full()
        .min_w_0()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(cx.theme().mono_font_size)
        .text_color(p.fg_2)
        .child(text.into())
}

/// 字节数转人类可读形式。
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Unix 秒转相对时间（「刚刚」「5 分钟前」「昨天」…），太久远的给出日期。
pub fn relative_time(unix_secs: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let Some(diff) = now.checked_sub(unix_secs) else {
        return civil_date(unix_secs);
    };
    if diff < 0 {
        return civil_date(unix_secs);
    }
    let (amount, unit) = match diff {
        0..=59 => return "刚刚".into(),
        60..=3599 => (diff / 60, "分钟"),
        3600..=86_399 => (diff / 3600, "小时"),
        _ => (diff / 86_400, "天"),
    };
    if unit == "天" && amount >= 7 {
        return civil_date(unix_secs);
    }
    format!("{amount} {unit}前")
}

/// Unix 秒转 `YYYY-MM-DD`（不依赖时区库，按 UTC 计算）。
pub fn civil_date(unix_secs: i64) -> String {
    // Howard Hinnant 的 civil_from_days 算法。
    let days = unix_secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

/// 权限模式名的中文标签（与 PWA 的循环顺序 auto → prompt → plan 对应）。
pub fn permission_mode_label(mode: &str) -> &'static str {
    match mode {
        "auto" => "自动",
        "prompt" => "询问",
        "plan" => "计划",
        _ => "未知",
    }
}

/// 会话槽位的中文标签。
pub fn slot_label(slot: &str) -> &str {
    match slot {
        "foreground" => "前台",
        "background" => "后台",
        "hosted" => "独立",
        "remote" => "远端只读",
        other => other,
    }
}

/// 会话 id（`ThreadId`，即 UUID）的字符串形式。
pub fn thread_id_text(id: &zhuye_protocol::ThreadId) -> String {
    id.to_string()
}

#[cfg(test)]
#[path = "widgets_tests.rs"]
mod tests;
