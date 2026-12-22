//! 待处理交互（挂起卡片）：工具 / Hook 审批、计划审批、结构化选择题、自由文本询问、MCP 交互。
//!
//! 回执按钮与文案对齐 PWA 的 `renderPendingDock`。发出回执后卡片先显示「已回复」，
//! 等桌面端的 `interaction_resolved` 事件到达才移除，避免重复提交。
//! 选择题见 [`question`]，自由文本询问见 [`ask`]。

mod ask;
mod question;

use std::collections::HashMap;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, Subscription, Window, div, prelude::*, px,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt,
    input::{Input, InputEvent, InputState},
    text::TextView,
};
use zhuye_mobile_core::{
    ops,
    reducer::{PendingCard, PendingKind},
};
use zhuye_protocol::{McpElicitationKind, PlanApprovalChoice, ReviewDecision, RiskLevel};

use super::chat_view::ChatView;
use crate::platform;
use crate::ui::{keyed, mono_block, pill};

/// 与 PWA 相同的默认拒绝原因。
const DENY_REASON: &str = "用户在移动端拒绝";

/// 回执按钮的样式。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BtnStyle {
    Primary,
    Outline,
    Danger,
}

impl ChatView {
    pub(super) fn render_pending(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cards: Vec<PendingCard> = self.model.pending.clone();
        if cards.is_empty() {
            self.ask_inputs.clear();
            self.custom_inputs.clear();
            self.deny_inputs.clear();
            return None;
        }
        self.prune_inputs(&cards);
        self.ensure_ask_inputs(&cards, window, cx);
        self.ensure_question_inputs(&cards, window, cx);
        self.ensure_deny_inputs(&cards, window, cx);
        let theme = cx.theme().clone();
        let views: Vec<AnyElement> = cards
            .iter()
            .map(|card| self.pending_card(card, &theme, cx))
            .collect();
        // 挂起区最多占半屏：卡片多或题目长时在区内滚动，给上方的消息列表留出一半。
        let half = window.viewport_size().height * 0.5;
        Some(
            div()
                .id("pending-dock")
                .flex_none()
                .max_h(half)
                .overflow_y_scroll()
                .px_3()
                .pt_2()
                .flex()
                .flex_col()
                .gap_2()
                .children(views)
                .into_any_element(),
        )
    }

    /// 丢掉已不在挂起列表里的请求所对应的作答与输入框。
    fn prune_inputs(&mut self, cards: &[PendingCard]) {
        let alive = |id: &str| cards.iter().any(|card| card.request_id == id);
        self.ask_inputs.retain(|id, _| alive(id));
        self.selections.retain(|id, _| alive(id));
        self.custom_inputs
            .retain(|key, _| key.split_once(':').is_some_and(|(id, _)| alive(id)));
        self.deny_inputs.retain(|id, _| alive(id));
    }

    /// 审批卡片的拒绝原因输入框；与 PWA 一样可选，留空则用默认原因。
    fn ensure_deny_inputs(
        &mut self,
        cards: &[PendingCard],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for card in cards {
            if !matches!(card.kind, PendingKind::Approval { .. }) {
                continue;
            }
            ensure_input(
                &mut self.deny_inputs,
                &mut self.subscriptions,
                &card.request_id,
                window,
                cx,
                |window, cx| InputState::new(window, cx).placeholder("拒绝原因（可选）"),
                Self::on_deny_input_event,
            );
        }
    }

    fn on_deny_input_event(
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

    /// 拒绝审批：原因取输入框，空白时回落到与 PWA 相同的默认文案。
    fn deny_approval(&mut self, request_id: &str, cx: &mut Context<Self>) {
        let Some(hook) = self.model.pending.iter().find_map(|card| {
            (card.request_id == request_id)
                .then_some(&card.kind)
                .and_then(|kind| match kind {
                    PendingKind::Approval { hook, .. } => Some(*hook),
                    _ => None,
                })
        }) else {
            return;
        };
        let typed = self
            .deny_inputs
            .get(request_id)
            .map(|input| input.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let reason = if typed.is_empty() {
            DENY_REASON.to_owned()
        } else {
            typed
        };
        self.respond(
            request_id,
            ops::approval(request_id, ReviewDecision::Deny { reason }, hook),
            cx,
        );
    }

    fn pending_card(
        &self,
        card: &PendingCard,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = card.request_id.as_str();
        let awaiting = self.responded.contains(id);
        let can_act = self.writable && !awaiting;
        let mut body: Vec<AnyElement> = Vec::new();
        let mut actions: Vec<AnyElement> = Vec::new();
        match &card.kind {
            PendingKind::Approval {
                hook,
                title,
                detail,
                risk,
            } => {
                body.push(title_row(title, theme));
                if *risk != RiskLevel::Low {
                    let (label, color) = match risk {
                        RiskLevel::High => ("高风险", theme.danger),
                        _ => ("中风险", theme.warning),
                    };
                    body.push(pill(label, color));
                }
                body.push(scroll_block(keyed("approval-detail", id), detail, theme));
                if can_act {
                    if let Some(input) = self.deny_inputs.get(id) {
                        body.push(Input::new(input).into_any_element());
                    }
                    let hook = *hook;
                    actions.push(self.action(
                        "approve",
                        "批准一次",
                        BtnStyle::Primary,
                        id,
                        move |id| ops::approval(id, ReviewDecision::Approve, hook),
                        cx,
                    ));
                    actions.push(self.action(
                        "approve-session",
                        "本会话允许",
                        BtnStyle::Outline,
                        id,
                        move |id| ops::approval(id, ReviewDecision::ApproveForSession, hook),
                        cx,
                    ));
                    actions.push(self.action_with(
                        "deny",
                        "拒绝",
                        BtnStyle::Danger,
                        id,
                        Self::deny_approval,
                        cx,
                    ));
                }
            }
            PendingKind::Plan {
                plan_id,
                task,
                markdown,
            } => {
                body.push(title_row("计划审批", theme));
                match markdown {
                    Some(markdown) => body.push(
                        TextView::markdown(
                            keyed("plan", card.request_id.clone()),
                            markdown.clone(),
                        )
                        .w_full()
                        .min_w_0()
                        .text_base()
                        .into_any_element(),
                    ),
                    None => body.push(scroll_block(
                        keyed("plan-task", id),
                        task.as_deref().unwrap_or(card.summary.as_str()),
                        theme,
                    )),
                }
                if can_act {
                    // 计划审批回执用的是计划 id；没有时退回请求 id（与 PWA 一致）。
                    let plan_id = if plan_id.is_empty() {
                        id
                    } else {
                        plan_id.as_str()
                    };
                    actions.push(self.action(
                        "plan-auto",
                        "自动模式执行",
                        BtnStyle::Primary,
                        plan_id,
                        |id| ops::plan_approval(id, PlanApprovalChoice::AutoMode),
                        cx,
                    ));
                    actions.push(self.action(
                        "plan-manual",
                        "逐项确认",
                        BtnStyle::Outline,
                        plan_id,
                        |id| ops::plan_approval(id, PlanApprovalChoice::ManualApprove),
                        cx,
                    ));
                    actions.push(self.action(
                        "plan-revise",
                        "退回修订",
                        BtnStyle::Danger,
                        plan_id,
                        |id| ops::plan_approval(id, PlanApprovalChoice::Revise),
                        cx,
                    ));
                }
            }
            PendingKind::Question { questions } => {
                body.push(title_row("需要你确认选项", theme));
                let (parts, buttons) = self.question_parts(id, questions, can_act, theme, cx);
                body.extend(parts);
                actions.extend(buttons);
            }
            PendingKind::AskUser { prompt, .. } => {
                body.push(title_row("需要补充输入", theme));
                let (parts, buttons) = self.ask_parts(id, prompt, can_act, cx);
                body.extend(parts);
                actions.extend(buttons);
            }
            PendingKind::McpElicitation {
                server,
                message,
                kind,
            } => {
                body.push(title_row(&format!("MCP 交互：{server}"), theme));
                body.push(div().text_sm().child(message.clone()).into_any_element());
                match kind {
                    McpElicitationKind::Form { .. } => body.push(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("表单请求：移动端只能整体同意或拒绝")
                            .into_any_element(),
                    ),
                    McpElicitationKind::Link { url } => {
                        body.push(mono_block(url.clone(), cx).into_any_element())
                    }
                }
                if can_act {
                    actions.push(self.action(
                        "mcp-accept",
                        "同意",
                        BtnStyle::Primary,
                        id,
                        |id| ops::mcp_elicitation_response(id, "accept", None),
                        cx,
                    ));
                    actions.push(self.action(
                        "mcp-decline",
                        "拒绝",
                        BtnStyle::Danger,
                        id,
                        |id| ops::mcp_elicitation_response(id, "decline", None),
                        cx,
                    ));
                }
            }
            PendingKind::Opaque { summary } => {
                body.push(title_row("待处理", theme));
                body.push(div().text_sm().child(summary.clone()).into_any_element());
            }
        }
        let footer = if awaiting {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("已回复，等待桌面端确认…")
                .into_any_element()
        } else if !self.writable {
            div()
                .text_xs()
                .text_color(theme.warning)
                .child("只读模式：桌面端未允许远程写入")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .children(actions)
                .into_any_element()
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.warning)
            .bg(theme.sidebar)
            .children(body)
            .child(footer)
            .into_any_element()
    }

    /// 构造一个回执按钮：点击时用 `make(request_id)` 生成的提交回复。
    fn action(
        &self,
        key: &'static str,
        label: &'static str,
        style: BtnStyle,
        request_id: &str,
        make: impl Fn(&str) -> zhuye_protocol::Submission + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = request_id.to_owned();
        self.button(
            key,
            label,
            style,
            request_id,
            cx.listener(move |this, _, _, cx| {
                this.respond(&id, make(&id), cx);
            }),
        )
    }

    /// 构造一个需要读取界面状态（作答、输入文本）的回执按钮。
    fn action_with(
        &self,
        key: &'static str,
        label: &'static str,
        style: BtnStyle,
        request_id: &str,
        method: fn(&mut ChatView, &str, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = request_id.to_owned();
        self.button(
            key,
            label,
            style,
            request_id,
            cx.listener(move |this, _, _, cx| method(this, &id, cx)),
        )
    }

    fn button(
        &self,
        key: &'static str,
        label: &'static str,
        style: BtnStyle,
        request_id: &str,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        div()
            .flex_1()
            .min_w(px(96.))
            .child(
                Button::new(keyed(key, request_id.to_owned()))
                    .when(style == BtnStyle::Primary, |b| b.primary())
                    .when(style == BtnStyle::Outline, |b| b.outline())
                    .when(style == BtnStyle::Danger, |b| b.danger())
                    .small()
                    .w_full()
                    .label(label)
                    .on_click(on_click),
            )
            .into_any_element()
    }
}

/// 按需创建一个输入框并订阅它的事件；同一个 `key` 只创建一次。
pub(super) fn ensure_input(
    inputs: &mut HashMap<String, Entity<InputState>>,
    subscriptions: &mut Vec<Subscription>,
    key: &str,
    window: &mut Window,
    cx: &mut Context<ChatView>,
    build: impl FnOnce(&mut Window, &mut Context<InputState>) -> InputState,
    on_event: fn(&mut ChatView, &InputEvent, &str, &mut Window, &mut Context<ChatView>),
) {
    use std::collections::hash_map::Entry;
    if let Entry::Vacant(entry) = inputs.entry(key.to_owned()) {
        let input = cx.new(|cx| build(window, cx));
        let event_key = key.to_owned();
        let subscription = cx.subscribe_in(&input, window, move |this, _, ev, window, cx| {
            on_event(this, ev, &event_key, window, cx)
        });
        subscriptions.push(subscription);
        entry.insert(input);
    }
}

fn title_row(text: &str, theme: &gpui_kit::component::Theme) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap_2()
        .text_sm()
        .font_semibold()
        .text_color(theme.warning)
        .child(Icon::new(IconName::TriangleAlert).small())
        .child(div().flex_1().min_w_0().child(text.to_owned()))
        .into_any_element()
}

/// 可滚动的等宽详情块（工具参数、决策预览等）。
fn scroll_block(id: ElementId, text: &str, theme: &gpui_kit::component::Theme) -> AnyElement {
    div()
        .id(id)
        .max_h(px(140.))
        .overflow_y_scroll()
        .p_2()
        .rounded(theme.radius)
        .bg(theme.background)
        .font_family(theme.mono_font_family.clone())
        .text_size(theme.mono_font_size)
        .text_color(theme.muted_foreground)
        .child(text.to_owned())
        .into_any_element()
}
