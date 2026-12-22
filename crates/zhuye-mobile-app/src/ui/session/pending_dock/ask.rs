//! 自由文本询问（`ask_user`）：一个输入框 + 发送 / 取消；空文本发送等同取消（与 PWA 一致）。

use gpui::{AnyElement, Context, Window, div, prelude::*};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use zhuye_mobile_core::{
    ops,
    reducer::{PendingCard, PendingKind},
};

use super::{BtnStyle, ChatView, ensure_input};
use crate::platform;

impl ChatView {
    /// 为每个 `ask_user` 卡片准备输入框；密文询问用密码框。
    pub(super) fn ensure_ask_inputs(
        &mut self,
        cards: &[PendingCard],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wanted: Vec<(String, bool, Option<String>)> = cards
            .iter()
            .filter_map(|card| match &card.kind {
                PendingKind::AskUser {
                    secret,
                    placeholder,
                    ..
                } => Some((card.request_id.clone(), *secret, placeholder.clone())),
                _ => None,
            })
            .collect();
        for (id, secret, placeholder) in wanted {
            ensure_input(
                &mut self.ask_inputs,
                &mut self.subscriptions,
                &id,
                window,
                cx,
                |window, cx| {
                    let state = InputState::new(window, cx).masked(secret);
                    match placeholder {
                        Some(text) if !text.is_empty() => state.placeholder(text),
                        _ => state.placeholder("输入回复…"),
                    }
                },
                Self::on_ask_input_event,
            );
        }
    }

    /// 询问正文与回执按钮。
    pub(super) fn ask_parts(
        &self,
        request_id: &str,
        prompt: &str,
        can_act: bool,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let mut body = vec![div().text_sm().child(prompt.to_owned()).into_any_element()];
        if let Some(input) = self.ask_inputs.get(request_id) {
            body.push(Input::new(input).into_any_element());
        }
        let mut actions = Vec::new();
        if can_act {
            actions.push(self.action_with(
                "ask-send",
                "发送",
                BtnStyle::Primary,
                request_id,
                Self::submit_ask,
                cx,
            ));
            actions.push(self.action_with(
                "ask-cancel",
                "取消",
                BtnStyle::Outline,
                request_id,
                Self::cancel_ask,
                cx,
            ));
        }
        (body, actions)
    }

    fn submit_ask(&mut self, request_id: &str, cx: &mut Context<Self>) {
        let text = self
            .ask_inputs
            .get(request_id)
            .map(|input| input.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if text.is_empty() {
            return;
        }
        self.respond(
            request_id,
            ops::ask_user_input_response(request_id, text),
            cx,
        );
    }

    /// 空文本即取消（与 PWA 一致）。
    fn cancel_ask(&mut self, request_id: &str, cx: &mut Context<Self>) {
        self.respond(request_id, ops::ask_user_input_response(request_id, ""), cx);
    }

    pub(super) fn on_ask_input_event(
        &mut self,
        ev: &InputEvent,
        request_id: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Focus => platform::show_keyboard(),
            InputEvent::Blur => platform::hide_keyboard(),
            InputEvent::Change => cx.notify(),
            // 桌面回车直接提交；手机上由「发送」按钮提交。
            InputEvent::PressEnter {
                shift: false,
                secondary: false,
            } if !platform::IS_MOBILE => self.submit_ask(request_id, cx),
            InputEvent::PressEnter { .. } => {}
        }
    }
}
