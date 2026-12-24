//! 会话条目渲染：用户气泡、全宽助手 markdown、克制思考块、单行工具调用卡片、系统提示与错误。
//!
//! 助手回复占满全宽以提升移动端窄屏阅读效率；复制按钮统一沉至条目下方弱化展示。

use gpui::{AnyElement, Context, ElementId, SharedString, Window, div, prelude::*, px, relative};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, StyledExt, text::TextView};
use zhuye_mobile_core::reducer::{ChatItem, Role, ToolState};

use super::chat_view::ChatView;
use crate::theme::{self, BUBBLE_RADIUS, PAGE_PAD_X};
use crate::ui::{code_surface, error_box};

/// 工具参数 / 输出最多显示的字符数，避免超长输出拖慢渲染。
const CLIP_CHARS: usize = 4000;

impl ChatView {
    /// 复制任意文本到剪贴板并轻提示。
    pub(super) fn copy_text(&self, text: &str, cx: &mut Context<Self>) {
        let result = crate::platform::clipboard_write(text);
        self.app.update(cx, |app, cx| match result {
            Ok(()) => app.toast(crate::state::ToastLevel::Success, "已复制", cx),
            Err(e) => app.toast(crate::state::ToastLevel::Error, e, cx),
        });
    }

    /// 弱化的微型复制按钮。
    fn copy_button(
        &self,
        id: impl Into<ElementId>,
        text: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Button::new(id.into())
            .ghost()
            .xsmall()
            .icon(IconName::Copy)
            .accessibility_label("复制")
            .on_click(cx.listener(move |this, _, _, cx| this.copy_text(&text, cx)))
            .into_any_element()
    }

    pub(super) fn render_row(
        &mut self,
        ix: usize,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(item_kind) = self.model.items.get(ix) else {
            return div().into_any_element();
        };
        let expanded = self.expanded.contains(&ix);
        match item_kind {
            ChatItem::Message {
                role: Role::User,
                text,
            } => user_bubble(text),
            ChatItem::Message {
                role: Role::Assistant,
                text,
            } => {
                if text.is_empty() {
                    div().into_any_element()
                } else {
                    let raw = text.clone();
                    let shared = self.cached_markdown(format!("msg:{ix}"), &raw);
                    // 全宽渲染 markdown，避免右侧按钮挤占手机屏正文宽度；复制沉至下方。
                    div()
                        .w_full()
                        .px(px(PAGE_PAD_X))
                        .py(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            TextView::markdown(("assistant", ix), shared)
                                .w_full()
                                .min_w_0()
                                .text_base()
                                .line_height(relative(1.58)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_start()
                                .opacity(0.65)
                                .child(self.copy_button(("copy-msg", ix), raw, cx)),
                        )
                        .into_any_element()
                }
            }
            ChatItem::Message {
                role: Role::System,
                text,
            } => notice(text),
            ChatItem::Thinking { text } => {
                if text.is_empty() {
                    div().into_any_element()
                } else {
                    let text = text.clone();
                    self.thinking_row(ix, &text, expanded, cx)
                }
            }
            ChatItem::ToolCall { .. } => {
                let item = item_kind.clone();
                self.tool_row(ix, &item, expanded, cx)
            }
            ChatItem::Notice { text } => notice(text),
            ChatItem::Error { code, message } => div()
                .w_full()
                .px(px(PAGE_PAD_X))
                .py(px(4.0))
                .child(error_box(format!("{message}（{code}）"), cx))
                .into_any_element(),
        }
    }

    fn thinking_row(
        &self,
        ix: usize,
        text: &str,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = theme::palette();
        div()
            .w_full()
            .px(px(PAGE_PAD_X))
            .py(px(3.0))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(4.0))
            .child(
                div()
                    .id(("think-toggle", ix))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded_full()
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.line_subtle)
                    .text_xs()
                    .text_color(p.fg_3)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.surface_2))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_expanded(ix, cx)))
                    .child(
                        Icon::new(if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .xsmall()
                        .text_color(p.fg_4),
                    )
                    .child(crate::ui::motion::pixel_twinkle_mark(
                        2.2, 1.0, p.accent, false,
                    ))
                    .child("思考过程"),
            )
            .when(expanded, |d| {
                d.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .gap(px(10.0))
                        .pl(px(6.0))
                        .pt(px(2.0))
                        .child(div().w(px(2.0)).flex_none().bg(p.line))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .line_height(relative(1.55))
                                        .text_color(p.fg_3)
                                        .child(clip(text, CLIP_CHARS)),
                                )
                                .child(div().flex().justify_start().opacity(0.65).child(
                                    self.copy_button(("copy-think", ix), text.to_owned(), cx),
                                )),
                        ),
                )
            })
            .into_any_element()
    }

    fn tool_row(
        &self,
        ix: usize,
        item: &ChatItem,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = theme::palette();
        let mono = cx.theme().mono_font_family.clone();
        let mono_size = cx.theme().mono_font_size;
        let ChatItem::ToolCall {
            tool_name,
            args,
            output,
            state,
            is_error,
            elapsed_ms,
            ..
        } = item
        else {
            return div().into_any_element();
        };
        let dot_color = match state {
            ToolState::Running => p.accent,
            ToolState::Done if *is_error => p.danger,
            ToolState::Done => p.ok,
        };
        let elapsed = elapsed_ms
            .map(|ms| {
                if ms < 1000 {
                    format!("{ms}ms")
                } else {
                    format!("{:.1}s", ms as f64 / 1000.0)
                }
            })
            .unwrap_or_default();
        div()
            .w_full()
            .px(px(PAGE_PAD_X))
            .py(px(3.0))
            .child(
                div()
                    .w_full()
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(p.line_subtle)
                    .bg(p.surface)
                    .overflow_hidden()
                    .child(
                        div()
                            .id(("tool-toggle", ix))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px(px(12.0))
                            .py(px(9.0))
                            .cursor_pointer()
                            .hover(|style| style.bg(p.surface_2))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.toggle_expanded(ix, cx)),
                            )
                            .child(crate::ui::motion::pulse_status_dot(
                                dot_color,
                                7.0,
                                matches!(state, ToolState::Running),
                            ))
                            .when(matches!(state, ToolState::Running), |r| {
                                r.child(crate::ui::motion::pixel_twinkle_mark(
                                    2.0, 0.9, p.accent, true,
                                ))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(p.fg_2)
                                    .truncate()
                                    .child(tool_name.clone()),
                            )
                            .when(!elapsed.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .font_family(mono.clone())
                                        .text_size(px(11.0))
                                        .text_color(p.fg_4)
                                        .child(elapsed),
                                )
                            })
                            .child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .xsmall()
                                .flex_none()
                                .text_color(p.fg_4),
                            ),
                    )
                    .when(expanded, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .px(px(12.0))
                                .pb(px(12.0))
                                .pt(px(2.0))
                                .when(!args.is_empty(), |d| {
                                    d.child(tool_section(
                                        ix,
                                        "参数",
                                        args,
                                        mono.clone(),
                                        mono_size,
                                        self.copy_button(
                                            (
                                                ElementId::from(("tool-copy", ix)),
                                                SharedString::from("参数"),
                                            ),
                                            args.clone(),
                                            cx,
                                        ),
                                    ))
                                })
                                .when(!output.is_empty(), |d| {
                                    d.child(tool_section(
                                        ix,
                                        "输出",
                                        output,
                                        mono.clone(),
                                        mono_size,
                                        self.copy_button(
                                            (
                                                ElementId::from(("tool-copy", ix)),
                                                SharedString::from("输出"),
                                            ),
                                            output.clone(),
                                            cx,
                                        ),
                                    ))
                                }),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn user_bubble(text: &str) -> AnyElement {
    let p = theme::palette();
    div()
        .w_full()
        .flex()
        .justify_end()
        .px(px(PAGE_PAD_X))
        .py(px(6.0))
        .child(
            div()
                .max_w(relative(0.82))
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(BUBBLE_RADIUS))
                .border_1()
                .border_color(p.user_bubble_line)
                .bg(p.user_bubble_bg)
                .text_color(p.fg)
                .text_base()
                .line_height(relative(1.55))
                .child(clip(text, CLIP_CHARS)),
        )
        .into_any_element()
}

fn notice(text: &str) -> AnyElement {
    let p = theme::palette();
    div()
        .w_full()
        .flex()
        .justify_center()
        .px(px(PAGE_PAD_X))
        .py(px(4.0))
        .child(
            div()
                .max_w(relative(0.9))
                .px(px(10.0))
                .py(px(3.0))
                .rounded_full()
                .bg(p.surface)
                .text_xs()
                .text_center()
                .text_color(p.fg_4)
                .child(text.to_owned()),
        )
        .into_any_element()
}

fn tool_section(
    ix: usize,
    name: &'static str,
    text: &str,
    mono: SharedString,
    mono_size: gpui::Pixels,
    copy: AnyElement,
) -> AnyElement {
    let p = theme::palette();
    let id: ElementId = (
        ElementId::from(("tool-section", ix)),
        SharedString::from(name),
    )
        .into();
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_xs().text_color(p.fg_4).child(name))
                .child(copy),
        )
        .child(
            code_surface().child(
                div()
                    .id(id)
                    .max_h(px(220.))
                    .overflow_y_scroll()
                    .p(px(10.0))
                    .text_color(p.fg_2)
                    .font_family(mono)
                    .text_size(mono_size)
                    .child(clip(text, CLIP_CHARS)),
            ),
        )
        .into_any_element()
}

/// 超出上限的文本单次扫描截断并标注原始长度。
fn clip(text: &str, max_chars: usize) -> String {
    let mut chars = text.char_indices();
    let Some((cut, _)) = chars.nth(max_chars) else {
        return text.to_owned();
    };
    let total = max_chars + 1 + chars.count();
    format!("{}\n…（已截断，共 {total} 字符）", &text[..cut])
}
