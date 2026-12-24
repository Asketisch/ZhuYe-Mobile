//! 挂起交互卡片：由实时事件或会话快照中的 `PendingInteraction` 构造。
//!
//! 对齐 PWA `renderPendingDock` 的五类卡片，支持从实时事件与快照 `InteractionKind::McpElicitation` 完整重建。

use serde_json::Value;
use zhuye_protocol::{
    ApprovalKind, ApprovalRequestEvent, AskUserInputEvent, AskUserQuestionEvent,
    McpElicitationEvent, McpElicitationKind, PendingInteraction, PlanReadyEvent, PlanRequestEvent,
    Question, RiskLevel,
};

/// 回执方式：`Approval` 走工具 / Hook 审批，`Plan` 走计划审批，其余见各变体说明。
#[derive(Debug, Clone, PartialEq)]
pub enum PendingKind {
    /// 工具 / Hook 审批，回执 `Op::ToolApproval` 或 `Op::HookApproval`。
    Approval {
        hook: bool,
        title: String,
        /// 待审批的参数（工具）或决策预览（Hook）。
        detail: String,
        risk: RiskLevel,
    },
    /// 计划审批，回执 `Op::PlanApproval`；`markdown` 在计划就绪（`plan_ready`）后才有。
    Plan {
        plan_id: String,
        task: Option<String>,
        markdown: Option<String>,
    },
    /// 结构化多选题，回执 `Op::AskUserQuestionResponse`。
    Question { questions: Vec<Question> },
    /// 自由文本询问，回执 `Op::AskUserInputResponse`。
    AskUser {
        prompt: String,
        secret: bool,
        placeholder: Option<String>,
    },
    /// MCP server 发起的交互请求，回执 `Op::McpElicitationResponse`。
    McpElicitation {
        server: String,
        message: String,
        kind: McpElicitationKind,
    },
    /// 快照里无法进一步解析的挂起项，仅展示摘要。
    Opaque { summary: String },
}

/// 一张待处理卡片；`request_id` 即回执时回传的 id。
#[derive(Debug, Clone, PartialEq)]
pub struct PendingCard {
    pub request_id: String,
    pub summary: String,
    pub kind: PendingKind,
}

/// 经 serde 取 id 的字符串形式（`PlanId` / `ThreadId` 均为透明包装的 UUID）。
pub(super) fn id_string<T: serde::Serialize>(id: &T) -> String {
    serde_json::to_value(id)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn str_field<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload.get(key).and_then(Value::as_str)
}

impl PendingCard {
    pub fn from_approval(ev: &ApprovalRequestEvent) -> Self {
        let kind = match &ev.kind {
            ApprovalKind::Tool { tool_name, args } => PendingKind::Approval {
                hook: false,
                title: format!("工具审批：{tool_name}"),
                detail: super::pretty_json(args),
                risk: ev.risk,
            },
            ApprovalKind::Hook {
                hook_name,
                decision_preview,
            } => PendingKind::Approval {
                hook: true,
                title: format!("Hook 审批：{hook_name}"),
                detail: decision_preview.clone(),
                risk: ev.risk,
            },
            ApprovalKind::Plan { plan_id, summary } => PendingKind::Plan {
                plan_id: id_string(plan_id),
                task: Some(summary.clone()),
                markdown: None,
            },
        };
        Self::new(ev.request_id.clone(), kind, String::new())
    }

    pub fn from_plan_request(ev: &PlanRequestEvent) -> Self {
        Self::new(
            id_string(&ev.plan_id),
            PendingKind::Plan {
                plan_id: id_string(&ev.plan_id),
                task: Some(ev.task.clone()),
                markdown: None,
            },
            ev.task.clone(),
        )
    }

    pub fn from_plan_ready(ev: &PlanReadyEvent) -> Self {
        Self::new(
            id_string(&ev.plan_id),
            PendingKind::Plan {
                plan_id: id_string(&ev.plan_id),
                task: None,
                markdown: Some(ev.markdown.clone()),
            },
            ev.markdown.clone(),
        )
    }

    pub fn from_question(ev: &AskUserQuestionEvent) -> Self {
        Self::new(
            ev.request_id.clone(),
            PendingKind::Question {
                questions: ev.questions.clone(),
            },
            String::new(),
        )
    }

    pub fn from_ask_user(ev: &AskUserInputEvent) -> Self {
        Self::new(
            ev.request_id.clone(),
            PendingKind::AskUser {
                prompt: ev.prompt.clone(),
                secret: ev.secret.unwrap_or(false),
                placeholder: ev.placeholder.clone(),
            },
            ev.prompt.clone(),
        )
    }

    pub fn from_mcp(ev: &McpElicitationEvent) -> Self {
        Self::new(
            ev.request_id.clone(),
            PendingKind::McpElicitation {
                server: ev.server.clone(),
                message: ev.message.clone(),
                kind: ev.kind.clone(),
            },
            ev.message.clone(),
        )
    }

    /// 由快照里的挂起项重建卡片（`payload` 与对应实时事件的字段同构）。
    pub fn from_snapshot(p: &PendingInteraction) -> Self {
        let payload = &p.payload;
        let parse_risk = || {
            payload
                .get("risk")
                .and_then(|v| serde_json::from_value::<RiskLevel>(v.clone()).ok())
                .unwrap_or_default()
        };
        let kind = match &p.kind {
            zhuye_protocol::InteractionKind::Tool { tool_name } => PendingKind::Approval {
                hook: false,
                title: format!("工具审批：{tool_name}"),
                detail: payload
                    .get("args")
                    .map(super::pretty_json)
                    .unwrap_or_else(|| super::pretty_json(payload)),
                risk: parse_risk(),
            },
            zhuye_protocol::InteractionKind::Hook { hook_name } => PendingKind::Approval {
                hook: true,
                title: format!("Hook 审批：{hook_name}"),
                detail: str_field(payload, "decision_preview")
                    .map(str::to_owned)
                    .unwrap_or_else(|| super::pretty_json(payload)),
                risk: parse_risk(),
            },
            zhuye_protocol::InteractionKind::Plan { plan_id } => PendingKind::Plan {
                plan_id: plan_id.clone(),
                task: str_field(payload, "task").map(str::to_owned),
                markdown: str_field(payload, "markdown").map(str::to_owned),
            },
            zhuye_protocol::InteractionKind::Question => PendingKind::Question {
                questions: payload
                    .get("questions")
                    .and_then(|v| serde_json::from_value::<Vec<Question>>(v.clone()).ok())
                    .unwrap_or_default(),
            },
            zhuye_protocol::InteractionKind::AskUser => PendingKind::AskUser {
                prompt: str_field(payload, "prompt")
                    .unwrap_or(&p.summary)
                    .to_string(),
                secret: payload
                    .get("secret")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                placeholder: str_field(payload, "placeholder").map(str::to_owned),
            },
            zhuye_protocol::InteractionKind::McpElicitation { server } => {
                match payload
                    .get("kind")
                    .and_then(|v| serde_json::from_value::<McpElicitationKind>(v.clone()).ok())
                {
                    Some(kind) => PendingKind::McpElicitation {
                        server: str_field(payload, "server").unwrap_or(server).to_string(),
                        message: str_field(payload, "message")
                            .unwrap_or(&p.summary)
                            .to_string(),
                        kind,
                    },
                    None => PendingKind::Opaque {
                        summary: p.summary.clone(),
                    },
                }
            }
        };
        Self::new(p.request_id.clone(), kind, p.summary.clone())
    }

    fn new(request_id: String, kind: PendingKind, summary: String) -> Self {
        Self {
            request_id,
            summary,
            kind,
        }
    }
}
