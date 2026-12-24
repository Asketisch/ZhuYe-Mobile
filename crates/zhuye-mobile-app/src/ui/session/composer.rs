//! 聊天视图的外围：标题栏、操作条（中断 / 压缩 / 重命名 / 权限模式）与输入框。
//!
//! 输入框行为：桌面回车发送、Shift+回车换行（与 PWA 一致）；手机回车换行，用发送按钮发送。
//! 会话运行中额外提供「引导」按钮，以 `steer`（priority = now）插入本轮。

use gpui::{AnyElement, Context, Window, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    Icon, IconName, Sizable, StyledExt, WindowExt as _,
    dialog::{DialogClose, DialogFooter},
    input::{Input, InputEvent, InputState, Textarea},
};
use zhuye_mobile_core::ops;

use super::chat_view::{ChatView, Link, link_status, mode_pill};
use crate::platform;
use crate::state::Nav;
use crate::theme::{self, COMPOSER_RADIUS};
use crate::ui::{header_bar, permission_mode_label, status_dot};

impl ChatView {
    pub(super) fn on_composer_event(
        &mut self,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::PressEnter {
                shift: false,
                secondary: false,
            } if !platform::IS_MOBILE => self.send_composer(false, window, cx),
            // Cmd / Ctrl + 回车在任何平台都视为发送。
            InputEvent::PressEnter {
                secondary: true, ..
            } => self.send_composer(false, window, cx),
            InputEvent::Focus => platform::show_keyboard(),
            InputEvent::Blur => platform::hide_keyboard(),
            // 发送按钮的可用状态随输入变化。
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => {}
        }
    }

    // 桌面预览的种子消息（`ZHUYE_MOBILE_SEND`）走的也是普通发送路径。
    pub fn seed_send(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |state, cx| state.set_value(text, window, cx));
        self.send_composer(false, window, cx);
    }

    pub(super) fn send_composer(
        &mut self,
        steer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.writable {
            return;
        }
        let text = self.composer.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let sub = if steer {
            ops::steer(text.clone())
        } else {
            ops::user_input(text.clone())
        };
        let before = self.model.items.len();
        if !self.send(sub.clone(), cx) {
            return;
        }
        // 立即上屏（与 PWA 一致），并交由 SnapshotSync 保留至快照确认或回显去重。
        self.sync
            .note_local_input(&mut self.model, &text, steer, &sub.id);
        self.composer
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.sync_rows(before, cx);
    }

    /// 一体式单层顶栏：返回、标题、模式标签、连接状态点、刷新；异常态在下方补充细提示条。
    pub(super) fn render_header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette();
        let title = self.header_title();
        let reason = match &self.link {
            Link::Reconnecting(reason) | Link::Failed(reason) if !reason.is_empty() => {
                Some((matches!(self.link, Link::Failed(_)), reason.clone()))
            }
            _ => None,
        };
        let snapshot_banner = (!self.model.items.is_empty())
            .then(|| self.snapshot_error.clone())
            .flatten();
        let truncated_banner = (self.model.records_truncated && !self.model.items.is_empty())
            .then_some(self.model.truncated_loaded_count);
        let mode = self.model.permission_mode.clone();
        let (dot_color, link_label) = link_status(&self.link);
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(
                header_bar()
                    .child(
                        Button::new("chat-back")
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
                            .text_base()
                            .font_semibold()
                            .text_color(p.fg)
                            .truncate()
                            .child(title),
                    )
                    .child(mode_pill(&mode))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(status_dot(dot_color, 7.0))
                            .when_some(link_label, |d, label| {
                                d.child(
                                    div().text_size(px(11.0)).text_color(dot_color).child(label),
                                )
                            }),
                    )
                    .child(
                        Button::new("chat-refresh")
                            .ghost()
                            .small()
                            .icon(IconName::RefreshCw)
                            .accessibility_label("刷新")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(true, cx))),
                    ),
            )
            .when_some(reason, |d, (is_failed, reason)| {
                let color = if is_failed { p.danger } else { p.warn };
                d.child(
                    div()
                        .flex_none()
                        .px_3()
                        .py(px(5.0))
                        .bg(color.opacity(0.10))
                        .border_b_1()
                        .border_color(color.opacity(0.28))
                        .text_xs()
                        .text_color(color)
                        .truncate()
                        .child(reason),
                )
            })
            .when_some(snapshot_banner, |d, err| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py(px(4.0))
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
                                .child(format!("历史未加载：{err}")),
                        )
                        .child(
                            Button::new("chat-banner-retry-snapshot")
                                .ghost()
                                .xsmall()
                                .label("重试")
                                .on_click(cx.listener(|this, _, _, cx| this.refresh(true, cx))),
                        ),
                )
            })
            .when_some(truncated_banner, |d, count| {
                d.child(
                    div()
                        .flex_none()
                        .px_3()
                        .py(px(4.0))
                        .bg(p.surface_2)
                        .border_b_1()
                        .border_color(p.line_subtle)
                        .text_xs()
                        .text_color(p.fg_3)
                        .truncate()
                        .child(format!(
                            "仅加载最近 {count} 条历史记录，更早内容保留在桌面端"
                        )),
                )
            })
            .into_any_element()
    }

    /// 轻盈单行横滑快捷操作条；只读时换成克制的顶部细提示。
    pub(super) fn render_actions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette();
        if !self.writable {
            let (reason, color) = if self.target.readonly() {
                ("当前桌面端正在查看另一台远端主机（只读）", p.warn)
            } else if !self.status_known {
                ("正在检查桌面端权限…", p.fg_3)
            } else {
                ("只读：桌面端未允许远程写入", p.warn)
            };
            return div()
                .flex_none()
                .px(px(16.0))
                .py(px(8.0))
                .bg(color.opacity(0.08))
                .border_t_1()
                .border_color(color.opacity(0.22))
                .text_xs()
                .text_color(color)
                .child(reason)
                .into_any_element();
        }
        let connected = self.submitter.is_some();
        let running = self.model.running;
        let mode = permission_mode_label(&self.model.permission_mode).to_owned();
        let chip = |id: &'static str, label: String, enabled: bool| {
            div()
                .id(id)
                .flex_none()
                .h(px(28.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(5.0))
                .rounded_full()
                .border_1()
                .border_color(p.line_subtle)
                .bg(p.surface_2)
                .text_xs()
                .text_color(if enabled { p.fg_2 } else { p.fg_4 })
                .when(!enabled, |d| d.opacity(0.48))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(p.surface_3).border_color(p.line))
                })
                .child(label)
        };
        div()
            .id("chat-actions-scroll")
            .flex_none()
            .w_full()
            .overflow_x_scroll()
            .px(px(12.0))
            .pt(px(6.0))
            .pb(px(4.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .when(running, |d| {
                d.child(
                    div()
                        .id("chat-interrupt")
                        .flex_none()
                        .h(px(28.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .rounded_full()
                        .border_1()
                        .border_color(p.danger.opacity(0.4))
                        .bg(p.danger.opacity(0.14))
                        .text_xs()
                        .text_color(p.danger)
                        .when(connected, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(p.danger.opacity(0.22)))
                                .on_click(cx.listener(|this, _, _, cx| this.interrupt(cx)))
                        })
                        .child(Icon::new(IconName::Square).xsmall())
                        .child("停止"),
                )
                .child(
                    div()
                        .flex_none()
                        .h(px(28.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .rounded_full()
                        .bg(p.accent_bg)
                        .text_xs()
                        .text_color(p.accent)
                        .child(Spinner::new().xsmall())
                        .child("运行中"),
                )
            })
            .child(
                chip("chat-compact", "压缩".to_owned(), connected).when(connected, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.compact(cx)))
                }),
            )
            .child(
                chip("chat-rename", "重命名".to_owned(), connected).when(connected, |d| {
                    d.on_click(cx.listener(|this, _, window, cx| this.rename_dialog(window, cx)))
                }),
            )
            .child(
                chip("chat-mode", format!("模式：{mode}"), connected).when(connected, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.cycle_permission_mode(cx)))
                }),
            )
            .into_any_element()
    }

    /// 底部胶囊输入框与圆形暖琥珀发送按钮；只读时不渲染。
    pub(super) fn render_composer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette();
        if !self.writable {
            return div().flex_none().h_2().into_any_element();
        }
        let connected = self.submitter.is_some();
        let empty = self.composer.read(cx).value().trim().is_empty();
        let can_send = connected && !empty;
        let running = self.model.running;
        div()
            .flex_none()
            .px(px(12.0))
            .pt(px(2.0))
            .pb(px(10.0))
            .child(
                div()
                    .w_full()
                    .min_h(px(48.0))
                    .flex()
                    .items_end()
                    .gap_2()
                    .pl(px(14.0))
                    .pr(px(6.0))
                    .py(px(6.0))
                    .rounded(px(COMPOSER_RADIUS))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.surface)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py(px(2.0))
                            .child(Textarea::new(&self.composer).appearance(false)),
                    )
                    .when(running, |d| {
                        d.child(
                            div()
                                .id("chat-steer")
                                .flex_none()
                                .h(px(34.0))
                                .px(px(12.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .border_1()
                                .border_color(p.accent_line)
                                .bg(p.accent_bg)
                                .text_xs()
                                .font_semibold()
                                .text_color(if can_send { p.accent } else { p.fg_4 })
                                .when(!can_send, |d| d.opacity(0.5))
                                .when(can_send, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.bg(p.accent.opacity(0.24)))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.send_composer(true, window, cx)
                                        }))
                                })
                                .child("引导"),
                        )
                    })
                    .child(
                        div()
                            .id("chat-send")
                            .w(px(34.0))
                            .h(px(34.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(if can_send { p.accent } else { p.fill })
                            .text_color(if can_send { p.on_accent } else { p.fg_4 })
                            .when(can_send, |d| {
                                d.cursor_pointer().hover(|s| s.bg(p.accent_hover)).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.send_composer(false, window, cx)
                                    }),
                                )
                            })
                            .child(Icon::new(IconName::ArrowUp).small()),
                    ),
            )
            .into_any_element()
    }

    /// 重命名会话：对话框里输入新标题后发送 `rename_session`。
    pub(super) fn rename_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .model
            .title
            .clone()
            .or_else(|| self.target.title().map(str::to_owned))
            .unwrap_or_default();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("新的会话标题");
            if !current.is_empty() {
                state.set_value(current, window, cx);
            }
            state
        });
        let view = cx.weak_entity();
        let sub_view = view.clone();
        let sub = cx.subscribe_in(&input, window, move |_, input, ev, window, cx| match ev {
            InputEvent::Focus => platform::show_keyboard(),
            InputEvent::Blur => platform::hide_keyboard(),
            InputEvent::PressEnter { .. } => {
                let title = input.read(cx).value().trim().to_owned();
                if !title.is_empty() {
                    let _ = sub_view.update(cx, |view, cx| view.rename(title, cx));
                }
                window.close_dialog(cx);
            }
            InputEvent::Change => {}
        });
        self.dialog_sub = Some(sub);
        window.open_dialog(cx, move |dialog, _, _| {
            let input = input.clone();
            let view = view.clone();
            dialog.title("重命名会话").child(Input::new(&input)).footer(
                DialogFooter::new()
                    .child(DialogClose::new().child(Button::new("rename-cancel").label("取消")))
                    .child(Button::new("rename-ok").primary().label("保存").on_click(
                        move |_, window, cx| {
                            let title = input.read(cx).value().trim().to_owned();
                            if !title.is_empty() {
                                let _ = view.update(cx, |view, cx| view.rename(title, cx));
                            }
                            window.close_dialog(cx);
                        },
                    )),
            )
        });
    }
}
