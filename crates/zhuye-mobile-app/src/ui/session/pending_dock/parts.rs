//! 挂起卡片共用小部件与输入框订阅辅助。

use std::collections::HashMap;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, Hsla, Subscription, Window, div, prelude::*, px,
};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt,
    input::{InputEvent, InputState},
};

use super::super::chat_view::ChatView;
use crate::platform;
use crate::theme;

/// 通用纯文本输入框事件处理（软键盘弹出/收起与刷新）。
pub(super) fn on_plain_input_event(
    _: &mut ChatView,
    ev: &InputEvent,
    _: &mut Window,
    cx: &mut Context<ChatView>,
) {
    match ev {
        InputEvent::Focus => platform::show_keyboard(),
        InputEvent::Blur => platform::hide_keyboard(),
        InputEvent::Change => cx.notify(),
        InputEvent::PressEnter { .. } => {}
    }
}

/// 按需创建一个输入框并按 `sub_key` 登记订阅；同一个 `key` 只创建一次。
pub(super) fn ensure_input<K, S>(
    inputs: &mut HashMap<K, Entity<InputState>>,
    subs: &mut HashMap<S, Subscription>,
    key: K,
    sub_key: S,
    window: &mut Window,
    cx: &mut Context<ChatView>,
    build: impl FnOnce(&mut Window, &mut Context<InputState>) -> InputState,
    on_event: impl Fn(&mut ChatView, &InputEvent, &K, &mut Window, &mut Context<ChatView>) + 'static,
) where
    K: Eq + std::hash::Hash + Clone + 'static,
    S: Eq + std::hash::Hash,
{
    use std::collections::hash_map::Entry;
    if let Entry::Vacant(entry) = inputs.entry(key) {
        let input = cx.new(|cx| build(window, cx));
        let event_key = entry.key().clone();
        let subscription = cx.subscribe_in(&input, window, move |this, _, ev, window, cx| {
            on_event(this, ev, &event_key, window, cx)
        });
        subs.insert(sub_key, subscription);
        entry.insert(input);
    }
}

pub(super) fn title_row(text: &str, accent: Hsla) -> AnyElement {
    let p = theme::palette();
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .text_sm()
        .font_semibold()
        .text_color(p.fg)
        .child(
            div()
                .w(px(30.0))
                .h(px(30.0))
                .flex_none()
                .rounded(px(9.0))
                .bg(accent.opacity(0.14))
                .border_1()
                .border_color(accent.opacity(0.32))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .small()
                        .flex_none()
                        .text_color(accent),
                ),
        )
        .child(div().flex_1().min_w_0().child(text.to_owned()))
        .into_any_element()
}

/// 按审批风险等级返回中文标签与语义色（复刻 affectUI Pro Approval Card 风险胶囊）。
pub(super) fn risk_badge(risk: zhuye_protocol::RiskLevel) -> (&'static str, Hsla) {
    let p = theme::palette();
    match risk {
        zhuye_protocol::RiskLevel::Low => ("低风险", p.ok),
        zhuye_protocol::RiskLevel::Medium => ("中风险", p.warn),
        zhuye_protocol::RiskLevel::High => ("高风险", p.danger),
    }
}

/// 可滚动的等宽详情块（工具参数、决策预览等）。
pub(super) fn scroll_block(id: ElementId, text: &str, cx: &App) -> AnyElement {
    let p = theme::palette();
    let theme = cx.theme();
    div()
        .id(id)
        .max_h(px(140.))
        .overflow_y_scroll()
        .p(px(10.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(p.term_line)
        .bg(p.term_bg)
        .font_family(theme.mono_font_family.clone())
        .text_size(theme.mono_font_size)
        .text_color(p.fg_2)
        .child(scroll_clip(text))
        .into_any_element()
}

fn scroll_clip(text: &str) -> String {
    const MAX: usize = 4000;
    let mut chars = text.char_indices();
    let Some((cut, _)) = chars.nth(MAX) else {
        return text.to_owned();
    };
    let total = MAX + 1 + chars.count();
    format!("{}\n…（已截断，共 {total} 字符）", &text[..cut])
}
