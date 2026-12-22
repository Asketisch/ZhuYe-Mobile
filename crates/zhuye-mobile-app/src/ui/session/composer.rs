//! 聊天视图的外围：标题栏、操作条（中断 / 压缩 / 重命名 / 权限模式）与输入框。
//!
//! 输入框行为：桌面回车发送、Shift+回车换行（与 PWA 一致）；手机回车换行，用发送按钮发送。
//! 会话运行中额外提供「引导」按钮，以 `steer`（priority = now）插入本轮。

use gpui::{AnyElement, Context, Window, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme, Disableable, IconName, Sizable, StyledExt, WindowExt as _,
    dialog::{DialogClose, DialogFooter},
    input::{Input, InputEvent, InputState, Textarea},
};
use zhuye_mobile_core::ops;

use super::chat_view::{ChatView, Link, link_pill, mode_pill};
use crate::platform;
use crate::ui::permission_mode_label;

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
        // 立即上屏（与 PWA 一致），并记住提交 id 以去重桌面端的回显。
        self.model.note_user_input(&text, steer, &sub.id);
        self.note_local_content_change();
        self.composer
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.sync_rows(before, cx);
    }

    /// 顶部状态条：会话标题、权限模式与连接状态。
    pub(super) fn render_header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let title = self.header_title();
        let reason = match &self.link {
            Link::Reconnecting(reason) | Link::Failed(reason) if !reason.is_empty() => {
                Some(reason.clone())
            }
            _ => None,
        };
        let mode = self.model.permission_mode.clone();
        let link = self.link.clone();
        div()
            .flex_none()
            .px_3()
            .py_1p5()
            .flex()
            .flex_col()
            .gap_0p5()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_semibold()
                            .truncate()
                            .child(title),
                    )
                    .child(mode_pill(&mode, &theme))
                    .child(link_pill(&link, &theme))
                    .child(
                        Button::new("chat-refresh")
                            .ghost()
                            .small()
                            .icon(IconName::RefreshCw)
                            .accessibility_label("刷新")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .when_some(reason, |d, reason| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(reason),
                )
            })
            .into_any_element()
    }

    /// 操作条；只读时换成提示。
    pub(super) fn render_actions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        if !self.writable {
            let reason = if self.target.readonly() {
                "当前桌面端正在查看另一台远端主机（只读）"
            } else {
                "只读：桌面端未允许远程写入"
            };
            return div()
                .flex_none()
                .px_3()
                .py_1p5()
                .text_xs()
                .text_color(theme.warning)
                .child(reason)
                .into_any_element();
        }
        let connected = self.submitter.is_some();
        let running = self.model.running;
        let mode = permission_mode_label(&self.model.permission_mode).to_owned();
        div()
            .flex_none()
            .px_2()
            .py_1()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(running.then(|| {
                Button::new("chat-interrupt")
                    .ghost()
                    .small()
                    .icon(IconName::Square)
                    .label("中断")
                    .disabled(!connected)
                    .on_click(cx.listener(|this, _, _, cx| this.interrupt(cx)))
            }))
            .child(
                Button::new("chat-compact")
                    .ghost()
                    .small()
                    .label("压缩")
                    .disabled(!connected)
                    .on_click(cx.listener(|this, _, _, cx| this.compact(cx))),
            )
            .child(
                Button::new("chat-rename")
                    .ghost()
                    .small()
                    .icon(IconName::Settings)
                    .label("重命名")
                    .disabled(!connected)
                    .on_click(cx.listener(|this, _, window, cx| this.rename_dialog(window, cx))),
            )
            .child(
                Button::new("chat-mode")
                    .ghost()
                    .small()
                    .label(format!("模式：{mode}"))
                    .disabled(!connected)
                    .on_click(cx.listener(|this, _, _, cx| this.cycle_permission_mode(cx))),
            )
            .child(div().flex_1())
            .children(running.then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(Spinner::new().xsmall())
                    .child("运行中")
            }))
            .into_any_element()
    }

    /// 输入区；只读时不渲染。
    pub(super) fn render_composer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        if !self.writable {
            return div().flex_none().h_2().into_any_element();
        }
        let connected = self.submitter.is_some();
        let empty = self.composer.read(cx).value().trim().is_empty();
        let running = self.model.running;
        div()
            .flex_none()
            .px_3()
            .pt_1()
            .pb_3()
            .flex()
            .items_end()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .p_2()
                    .rounded(theme.radius_2xl())
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.sidebar)
                    .child(Textarea::new(&self.composer).appearance(false)),
            )
            .children(running.then(|| {
                Button::new("chat-steer")
                    .outline()
                    .small()
                    .label("引导")
                    .disabled(empty || !connected)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.send_composer(true, window, cx)),
                    )
            }))
            .child(
                Button::new("chat-send")
                    .primary()
                    .small()
                    .icon(IconName::ArrowUp)
                    .accessibility_label("发送")
                    .disabled(empty || !connected)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.send_composer(false, window, cx)),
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
