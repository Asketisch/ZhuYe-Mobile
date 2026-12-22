//! 结构化选择题（`question`）：每题的选项按钮 + 「自定义补充」输入框，整体提交或跳过。
//!
//! 作答格式与 PWA 的 `renderPendingDock` 一致：每题一条 [`Answer`]，没作答或跳过的题留空。

use gpui::{AnyElement, App, Context, Window, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    Disableable, Sizable,
    input::{Input, InputEvent, InputState},
};
use zhuye_mobile_core::{
    ops,
    reducer::{PendingCard, PendingKind},
};
use zhuye_protocol::{Answer, Question};

use super::super::chat_view::Selection;
use super::{BtnStyle, ChatView, ensure_input};
use crate::platform;
use crate::ui::keyed;

/// 「自定义补充」输入框的占位文案。
const CUSTOM_PLACEHOLDER: &str = "自定义补充（可选）";

/// 第 `qi` 题的自定义输入在 `custom_inputs` 里的键。
fn custom_key(request_id: &str, qi: usize) -> String {
    format!("{request_id}:{qi}")
}

impl ChatView {
    /// 为每道题准备「自定义补充」输入框，并把作答状态补齐到题数。
    pub(super) fn ensure_question_inputs(
        &mut self,
        cards: &[PendingCard],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wanted: Vec<(String, usize)> = cards
            .iter()
            .filter_map(|card| match &card.kind {
                PendingKind::Question { questions } => {
                    Some((card.request_id.clone(), questions.len()))
                }
                _ => None,
            })
            .collect();
        for (id, count) in wanted {
            self.selections
                .entry(id.clone())
                .or_default()
                .resize_with(count, Selection::default);
            for qi in 0..count {
                ensure_input(
                    &mut self.custom_inputs,
                    &mut self.subscriptions,
                    &custom_key(&id, qi),
                    window,
                    cx,
                    |window, cx| InputState::new(window, cx).placeholder(CUSTOM_PLACEHOLDER),
                    Self::on_custom_input_event,
                );
            }
        }
    }

    /// 各题的选项块与「提交回答 / 跳过」按钮。
    pub(super) fn question_parts(
        &self,
        request_id: &str,
        questions: &[Question],
        can_act: bool,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let body = questions
            .iter()
            .enumerate()
            .map(|(qi, question)| self.question_block(request_id, qi, question, can_act, theme, cx))
            .collect();
        let mut actions = Vec::new();
        if can_act {
            actions.push(self.action_with(
                "question-submit",
                "提交回答",
                BtnStyle::Primary,
                request_id,
                Self::submit_answers,
                cx,
            ));
            actions.push(self.action_with(
                "question-skip",
                "跳过",
                BtnStyle::Outline,
                request_id,
                Self::skip_answers,
                cx,
            ));
        }
        (body, actions)
    }

    /// 一道选择题：选项即按钮，单选互斥、多选可叠加；下方是自定义补充。
    fn question_block(
        &self,
        request_id: &str,
        qi: usize,
        question: &Question,
        interactive: bool,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selection = self
            .selections
            .get(request_id)
            .and_then(|s| s.get(qi))
            .cloned()
            .unwrap_or_default();
        let heading = if question.header.is_empty() {
            question.question.clone()
        } else {
            format!("[{}] {}", question.header, question.question)
        };
        let multi = question.multi_select;
        let rid = request_id.to_owned();
        let mut block = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_sm().child(heading))
            .children(question.options.iter().enumerate().map(|(oi, option)| {
                let chosen = selection.chosen.contains(&oi);
                let label = if option.description.is_empty() {
                    option.label.clone()
                } else {
                    format!("{} — {}", option.label, option.description)
                };
                let rid = rid.clone();
                div().w_full().child(
                    Button::new(keyed("q-opt", format!("{rid}:{qi}:{oi}")))
                        .when(chosen, |b| b.primary())
                        .when(!chosen, |b| b.outline())
                        .small()
                        .w_full()
                        .label(label)
                        .disabled(!interactive)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_option(&rid, qi, oi, multi, cx)
                        })),
                )
            }))
            .when(multi, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("可多选"),
                )
            });
        if let Some(input) = self.custom_inputs.get(&custom_key(request_id, qi)) {
            block = block.child(
                div()
                    .pt_1()
                    .child(Input::new(input).small().disabled(!interactive)),
            );
        }
        block.into_any_element()
    }

    fn toggle_option(
        &mut self,
        request_id: &str,
        qi: usize,
        oi: usize,
        multi_select: bool,
        cx: &mut Context<Self>,
    ) {
        let selections = self.selections.entry(request_id.to_owned()).or_default();
        if selections.len() <= qi {
            selections.resize_with(qi + 1, Selection::default);
        }
        let chosen = &mut selections[qi].chosen;
        if multi_select {
            if chosen.contains(&oi) {
                chosen.retain(|chosen| *chosen != oi);
            } else {
                chosen.push(oi);
                chosen.sort_unstable();
            }
        } else {
            *chosen = vec![oi];
        }
        cx.notify();
    }

    /// 由当前作答生成回执：每题一条；`skip` 或没作答的题留空。
    fn answers(&self, request_id: &str, skip: bool, cx: &App) -> Vec<Answer> {
        let count = match self
            .model
            .pending
            .iter()
            .find(|card| card.request_id == request_id)
        {
            Some(PendingCard {
                kind: PendingKind::Question { questions },
                ..
            }) => questions.len(),
            _ => return Vec::new(),
        };
        let selections = self.selections.get(request_id).map(Vec::as_slice);
        (0..count)
            .map(|qi| {
                let Some(selection) = selections.and_then(|s| s.get(qi)).filter(|_| !skip) else {
                    return Answer {
                        selected: Vec::new(),
                        custom: None,
                    };
                };
                let custom = self
                    .custom_inputs
                    .get(&custom_key(request_id, qi))
                    .map(|input| input.read(cx).value().trim().to_owned())
                    .filter(|text| !text.is_empty());
                Answer {
                    selected: selection.chosen.clone(),
                    custom,
                }
            })
            .collect()
    }

    fn submit_answers(&mut self, request_id: &str, cx: &mut Context<Self>) {
        let answers = self.answers(request_id, false, cx);
        self.respond(
            request_id,
            ops::ask_user_question_response(request_id, answers),
            cx,
        );
    }

    /// 跳过：每题都不选、不填（与 PWA 一致）。
    fn skip_answers(&mut self, request_id: &str, cx: &mut Context<Self>) {
        let answers = self.answers(request_id, true, cx);
        self.respond(
            request_id,
            ops::ask_user_question_response(request_id, answers),
            cx,
        );
    }

    fn on_custom_input_event(
        &mut self,
        ev: &InputEvent,
        _: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Focus => platform::show_keyboard(),
            InputEvent::Blur => platform::hide_keyboard(),
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => {}
        }
    }
}
