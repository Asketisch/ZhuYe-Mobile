//! 结构化选择题（`question`）：每题的选项按钮 + 「自定义补充」输入框，整体提交或跳过。
//!
//! 作答格式与 PWA 的 `renderPendingDock` 一致：每题一条 [`Answer`]，没作答或跳过的题留空。

use gpui::{AnyElement, App, Context, Window, div, prelude::*, px};
use gpui_kit::component::{
    Disableable, Icon, IconName, Sizable, StyledExt,
    input::{Input, InputState},
};
use zhuye_mobile_core::{
    ops,
    reducer::{PendingCard, PendingKind},
};
use zhuye_protocol::{Answer, Question};

use super::super::chat_view::Selection;
use super::{BtnStyle, ChatView, ensure_input, on_plain_input_event};
use crate::theme::{self, CONTROL_MIN_H};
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
                let key = custom_key(&id, qi);
                ensure_input(
                    &mut self.custom_inputs,
                    &mut self.input_subs,
                    &key,
                    &key,
                    window,
                    cx,
                    |window, cx| InputState::new(window, cx).placeholder(CUSTOM_PLACEHOLDER),
                    on_plain_input_event,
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
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let body = questions
            .iter()
            .enumerate()
            .map(|(qi, question)| self.question_block(request_id, qi, question, can_act, cx))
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

    /// 一道选择题：单选圆点 / 多选方框原生触控行；下方是自定义补充。
    fn question_block(
        &self,
        request_id: &str,
        qi: usize,
        question: &Question,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = theme::palette();
        let selection = self
            .selections
            .get(request_id)
            .and_then(|s| s.get(qi))
            .cloned()
            .unwrap_or_default();
        let heading = if question.header.is_empty() {
            question.question.clone()
        } else {
            format!("{} · {}", question.header, question.question)
        };
        let multi = question.multi_select;
        let rid = request_id.to_owned();
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_semibold()
                            .text_color(p.fg)
                            .child(heading),
                    )
                    .when(multi, |d| {
                        d.child(div().flex_none().text_xs().text_color(p.fg_4).child("多选"))
                    }),
            )
            .children(question.options.iter().enumerate().map(|(oi, option)| {
                let chosen = selection.chosen.contains(&oi);
                let rid = rid.clone();
                let indicator = div()
                    .w(px(18.0))
                    .h(px(18.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!multi, |d| d.rounded_full())
                    .when(multi, |d| d.rounded(px(5.0)))
                    .border_1()
                    .border_color(if chosen { p.accent } else { p.line_strong })
                    .when(chosen && multi, |d| d.bg(p.accent).text_color(p.on_accent))
                    .when(chosen && multi, |d| {
                        d.child(Icon::new(IconName::Check).xsmall())
                    })
                    .when(chosen && !multi, |d| {
                        d.child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(p.accent))
                    });
                div()
                    .id(keyed("q-opt", format!("{rid}:{qi}:{oi}")))
                    .w_full()
                    .min_h(px(CONTROL_MIN_H))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(if chosen { p.accent } else { p.line_subtle })
                    .bg(if chosen { p.accent_bg } else { p.surface_2 })
                    .when(!interactive, |d| d.opacity(0.6))
                    .when(interactive, |d| {
                        d.cursor_pointer()
                            .hover(|s| {
                                s.bg(if chosen { p.accent_bg } else { p.surface_3 })
                                    .border_color(if chosen { p.accent } else { p.line })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_option(&rid, qi, oi, multi, cx)
                            }))
                    })
                    .child(indicator)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(if chosen { p.fg } else { p.fg_2 })
                                    .child(option.label.clone()),
                            )
                            .when(!option.description.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(p.fg_4)
                                        .child(option.description.clone()),
                                )
                            }),
                    )
            }));
        if let Some(input) = self.custom_inputs.get(&custom_key(request_id, qi)) {
            block = block.child(
                div()
                    .pt(px(2.0))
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
                if skip {
                    return Answer {
                        selected: Vec::new(),
                        custom: None,
                    };
                }
                let selected = selections
                    .and_then(|s| s.get(qi))
                    .map(|s| s.chosen.clone())
                    .unwrap_or_default();
                let custom = self
                    .custom_inputs
                    .get(&custom_key(request_id, qi))
                    .map(|input| input.read(cx).value().trim().to_owned())
                    .filter(|text| !text.is_empty());
                Answer { selected, custom }
            })
            .collect()
    }

    fn submit_answers(&mut self, request_id: &str, cx: &mut Context<Self>) {
        if !self.writable || self.responded.contains(request_id) {
            return;
        }
        let answers = self.answers(request_id, false, cx);
        self.respond(
            request_id,
            ops::ask_user_question_response(request_id, answers),
            cx,
        );
    }

    /// 跳过：每题都不选、不填（与 PWA 一致）。
    fn skip_answers(&mut self, request_id: &str, cx: &mut Context<Self>) {
        if !self.writable || self.responded.contains(request_id) {
            return;
        }
        let answers = self.answers(request_id, true, cx);
        self.respond(
            request_id,
            ops::ask_user_question_response(request_id, answers),
            cx,
        );
    }
}
