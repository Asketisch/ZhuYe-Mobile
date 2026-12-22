//! 会话条目渲染：用户气泡、助手 markdown、思考块、工具调用卡片、系统提示与错误。
//!
//! 文案与折叠行为对齐 PWA：用户消息靠右，助手消息全宽 markdown，工具调用默认折叠、点击展开。

use gpui::{AnyElement, Context, ElementId, SharedString, Window, div, prelude::*, relative};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, text::TextView};
use zhuye_mobile_core::reducer::{ChatItem, Role, ToolState};

use super::chat_view::ChatView;
use crate::ui::{error_box, pill};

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

    /// 行内的小复制按钮。
    fn copy_button(
        &self,
        id: impl Into<ElementId>,
        text: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Button::new(id.into())
            .ghost()
            .small()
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
        let theme = cx.theme().clone();
        let Some(item_kind) = self.model.items.get(ix) else {
            return div().into_any_element();
        };
        let expanded = self.expanded.contains(&ix);
        match item_kind {
            ChatItem::Message {
                role: Role::User,
                text,
            } => user_bubble(text, &theme),
            ChatItem::Message {
                role: Role::Assistant,
                text,
            } => {
                if text.is_empty() {
                    div().into_any_element()
                } else {
                    let raw = text.clone();
                    let shared = self.cached_markdown(format!("msg:{ix}"), &raw);
                    // 助手回复右侧放一个复制按钮：复制的是 markdown 原文。
                    div()
                        .w_full()
                        .px_1()
                        .flex()
                        .items_start()
                        .gap_1()
                        .child(
                            TextView::markdown(("assistant", ix), shared)
                                .flex_1()
                                .min_w_0()
                                .text_base(),
                        )
                        .child(self.copy_button(("copy-msg", ix), raw, cx))
                        .into_any_element()
                }
            }
            ChatItem::Message {
                role: Role::System,
                text,
            } => notice(text, &theme),
            ChatItem::Thinking { text } => {
                if text.is_empty() {
                    div().into_any_element()
                } else {
                    let text = text.clone();
                    self.thinking_row(ix, &text, expanded, &theme, cx)
                }
            }
            ChatItem::ToolCall { .. } => {
                let item = item_kind.clone();
                self.tool_row(ix, &item, expanded, &theme, cx)
            }
            ChatItem::Notice { text } => notice(text, &theme),
            ChatItem::Error { code, message } => error_box(format!("{message}（{code}）"), cx),
        }
    }

    fn thinking_row(
        &self,
        ix: usize,
        text: &str,
        expanded: bool,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .w_full()
            .px_1()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .child(
                Button::new(("think-toggle", ix))
                    .ghost()
                    .small()
                    .icon(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .label("思考过程")
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_expanded(ix, cx))),
            )
            .when(expanded, |d| {
                d.child(
                    div()
                        .ml_2()
                        .pl_3()
                        .border_l_2()
                        .border_color(theme.border)
                        .text_sm()
                        .line_height(relative(1.5))
                        .text_color(theme.muted_foreground)
                        .child(clip(text, CLIP_CHARS)),
                )
                .child(self.copy_button(("copy-think", ix), text.to_owned(), cx))
            })
            .into_any_element()
    }

    fn tool_row(
        &self,
        ix: usize,
        item: &ChatItem,
        expanded: bool,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
        let (state_label, color) = match state {
            ToolState::Running => ("运行中", theme.info),
            ToolState::Done if *is_error => ("失败", theme.danger),
            ToolState::Done => ("完成", theme.success),
        };
        let elapsed = elapsed_ms
            .map(|ms| {
                if ms < 1000 {
                    format!(" · {ms} ms")
                } else {
                    format!(" · {:.1} s", ms as f64 / 1000.0)
                }
            })
            .unwrap_or_default();
        div()
            .w_full()
            .px_1()
            .child(
                div()
                    .w_full()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .child(
                        div()
                            .id(("tool-toggle", ix))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.accent))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.toggle_expanded(ix, cx)),
                            )
                            .child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .small()
                                .text_color(theme.muted_foreground),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_sm()
                                    .truncate()
                                    .child(tool_name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(elapsed),
                            )
                            .child(pill(state_label, color)),
                    )
                    .when(expanded, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .px_3()
                                .pb_3()
                                .when(!args.is_empty(), |d| {
                                    d.child(tool_section(
                                        ix,
                                        "参数",
                                        args,
                                        theme,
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
                                        theme,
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

fn user_bubble(text: &str, theme: &gpui_kit::component::Theme) -> AnyElement {
    div()
        .w_full()
        .flex()
        .justify_end()
        .px_1()
        .child(
            div()
                .max_w(relative(0.85))
                .px_3()
                .py_2()
                .rounded(theme.radius_2xl())
                .bg(theme.primary)
                .text_color(theme.primary_foreground)
                .text_base()
                .child(clip(text, CLIP_CHARS)),
        )
        .into_any_element()
}

fn notice(text: &str, theme: &gpui_kit::component::Theme) -> AnyElement {
    div()
        .w_full()
        .flex()
        .justify_center()
        .py_1()
        .child(
            div()
                .max_w(relative(0.9))
                .px_2()
                .text_xs()
                .text_center()
                .text_color(theme.muted_foreground)
                .child(text.to_owned()),
        )
        .into_any_element()
}

fn tool_section(
    ix: usize,
    name: &'static str,
    text: &str,
    theme: &gpui_kit::component::Theme,
    copy: AnyElement,
) -> AnyElement {
    let id: ElementId = (
        ElementId::from(("tool-section", ix)),
        SharedString::from(name),
    )
        .into();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(name),
                )
                .child(copy),
        )
        .child(
            div()
                .id(id)
                .max_h(gpui::px(220.))
                .overflow_y_scroll()
                .p_2()
                .rounded(theme.radius)
                .bg(theme.background)
                .text_color(theme.muted_foreground)
                .font_family(theme.mono_font_family.clone())
                .text_size(theme.mono_font_size)
                .child(clip(text, CLIP_CHARS)),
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
