//! 共用小部件与格式化工具：页面容器、卡片、标签、提示块、等宽文本与相对时间。

use gpui::{AnyElement, App, Div, ElementId, Hsla, SharedString, Stateful, div, prelude::*};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, StyledExt};

/// 页面外层：可滚动、带内边距的纵向容器。`id` 需在窗口内唯一（同一时刻只渲染栈顶一屏）。
pub fn page(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
}

/// 卡片容器。
pub fn card(cx: &App) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().sidebar)
}

/// 带字符串键的元素 id。`ElementId` 不接受 `(&str, String)`，但接受 `(ElementId, SharedString)`。
pub fn keyed(prefix: &'static str, key: impl Into<SharedString>) -> ElementId {
    (ElementId::from(prefix), key.into()).into()
}

/// 小节标题。
pub fn section_title(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .mt_1()
        .text_sm()
        .font_semibold()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
        .into_any_element()
}

/// 扫码按钮图标（随 `platform::AppAssets` 额外嵌入，不在组件默认图标集中）。
pub fn scan_qr_icon() -> Icon {
    Icon::empty().path(gpui_kit::assets::IconName::ScanQrCode.path())
}

/// 彩色标签（状态、槽位等）。
pub fn pill(text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div()
        .px_2()
        .py_0p5()
        .rounded_full()
        .flex_none()
        .text_xs()
        .whitespace_nowrap()
        .bg(color.opacity(0.18))
        .text_color(color)
        .child(text.into())
        .into_any_element()
}

/// 错误提示块。
pub fn error_box(message: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_start()
        .gap_2()
        .p_3()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().danger)
        .text_sm()
        .text_color(cx.theme().danger)
        .child(Icon::new(IconName::CircleAlert).small())
        .child(div().flex_1().min_w_0().child(message.into()))
        .into_any_element()
}

/// 居中的空状态提示。
pub fn empty_hint(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .w_full()
        .py_8()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(IconName::Inbox).large())
        .child(div().px_4().text_center().child(text.into()))
        .into_any_element()
}

/// 加载中：转圈 + 文本。
pub fn loading_row(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .py_2()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(Spinner::new().small())
        .child(div().child(text.into()))
        .into_any_element()
}

/// 等宽文本块（参数、输出、源码）。
pub fn mono_block(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .w_full()
        .min_w_0()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(cx.theme().mono_font_size)
        .text_color(cx.theme().muted_foreground)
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
