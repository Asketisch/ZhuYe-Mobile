//! `zhuye_protocol::Submission` 构造器：移动端可发送的全部操作。
//!
//! 与内嵌 PWA `server/web/app.js` 发送的 Op 逐一对齐；这里用 `zhuye_protocol::Op` 强类型构造，
//! 字段名由编译期保证与线格式一致（`type` 标签 snake_case）。

use serde_json::Value;
use zhuye_protocol::{
    Answer, AskUserAnswer, McpElicitationResponse, Op, PermissionMode, PlanApprovalChoice,
    ReviewDecision, SteeringPriorityMirror, Submission, ThreadSettingsOverrides, UserInputItem,
};

/// 生成提交 id。服务端用同一 id 回传由此产生的全部事件，`mob-` 前缀便于在桌面端日志里区分来源。
pub fn new_submission_id() -> String {
    format!("mob-{}", uuid::Uuid::new_v4().simple())
}

fn wrap(op: Op) -> Submission {
    Submission::with_id(new_submission_id(), op)
}

fn text_items(text: String) -> Vec<UserInputItem> {
    vec![UserInputItem::Text { text }]
}

/// 新一轮用户输入。
pub fn user_input(text: impl Into<String>) -> Submission {
    wrap(Op::UserInput {
        items: text_items(text.into()),
        thread_settings: ThreadSettingsOverrides::default(),
    })
}

/// 回合中途引导（不打断当前回合，在下一个安全点注入）。
pub fn steer(text: impl Into<String>) -> Submission {
    wrap(Op::Steer {
        priority: SteeringPriorityMirror::Now,
        items: text_items(text.into()),
    })
}

/// 中断当前回合。
pub fn interrupt() -> Submission {
    wrap(Op::Interrupt { child_id: None })
}

/// 手动压缩上下文，可附带给摘要器的额外指示。
pub fn compact(instructions: Option<String>) -> Submission {
    wrap(Op::Compact { instructions })
}

/// 重命名当前会话。
pub fn rename_session(title: impl Into<String>) -> Submission {
    wrap(Op::RenameSession {
        title: title.into(),
    })
}

/// 切换会话权限模式。
pub fn set_permission_mode(mode: PermissionMode) -> Submission {
    wrap(Op::SetPermissionMode { mode })
}

/// 由桌面端下发的模式名（`auto` / `prompt` / `plan` …）解析权限模式。
pub fn permission_mode_from_str(name: &str) -> Option<PermissionMode> {
    serde_json::from_value::<PermissionMode>(Value::String(name.to_string())).ok()
}

/// PWA 的权限模式循环顺序：`auto → prompt → plan → auto`。
pub fn next_permission_mode(current: &str) -> PermissionMode {
    let order = ["auto", "prompt", "plan"];
    let idx = order.iter().position(|m| *m == current).unwrap_or(0);
    let next = order[(idx + 1) % order.len()];
    permission_mode_from_str(next).unwrap_or(PermissionMode::Auto)
}

/// 回复工具 / Hook 审批请求。
pub fn approval(id: impl Into<String>, decision: ReviewDecision, hook: bool) -> Submission {
    let id = id.into();
    wrap(if hook {
        Op::HookApproval { id, decision }
    } else {
        Op::ToolApproval { id, decision }
    })
}

/// 回复计划审批（`auto_mode` 自动执行 / `manual_approve` 逐项确认 / `revise` 退回修订）。
pub fn plan_approval(id: impl Into<String>, choice: PlanApprovalChoice) -> Submission {
    wrap(Op::PlanApproval {
        id: id.into(),
        choice,
    })
}

/// 回复结构化多选题；`answers` 与问题一一对应。
pub fn ask_user_question_response(id: impl Into<String>, answers: Vec<Answer>) -> Submission {
    wrap(Op::AskUserQuestionResponse {
        id: id.into(),
        answers: AskUserAnswer { answers },
    })
}

/// 回复自由文本询问；空字符串表示取消。
pub fn ask_user_input_response(id: impl Into<String>, text: impl Into<String>) -> Submission {
    wrap(Op::AskUserInputResponse {
        id: id.into(),
        text: text.into(),
    })
}

/// 回复 MCP server 发起的交互请求；`action` 取 `accept` / `decline` / `cancel`。
pub fn mcp_elicitation_response(
    id: impl Into<String>,
    action: impl Into<String>,
    content: Option<Value>,
) -> Submission {
    wrap(Op::McpElicitationResponse(McpElicitationResponse {
        id: id.into(),
        action: action.into(),
        content,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn op_json(s: &Submission) -> Value {
        serde_json::to_value(&s.op).unwrap()
    }

    #[test]
    fn user_input_matches_pwa_wire_shape() {
        let s = user_input("hi");
        assert!(s.id.starts_with("mob-"));
        assert_eq!(
            op_json(&s),
            json!({"type": "user_input", "items": [{"type": "text", "text": "hi"}], "thread_settings": {}})
        );
    }

    #[test]
    fn steer_uses_now_priority() {
        assert_eq!(
            op_json(&steer("x")),
            json!({"type": "steer", "priority": "now", "items": [{"type": "text", "text": "x"}]})
        );
    }

    #[test]
    fn interrupt_compact_rename_mode() {
        assert_eq!(op_json(&interrupt()), json!({"type": "interrupt"}));
        assert_eq!(
            op_json(&compact(None)),
            json!({"type": "compact", "instructions": null})
        );
        assert_eq!(
            op_json(&rename_session("t")),
            json!({"type": "rename_session", "title": "t"})
        );
        assert_eq!(
            op_json(&set_permission_mode(PermissionMode::Plan)),
            json!({"type": "set_permission_mode", "mode": "plan"})
        );
    }

    #[test]
    fn permission_mode_cycle_matches_pwa() {
        assert_eq!(next_permission_mode("auto"), PermissionMode::Prompt);
        assert_eq!(next_permission_mode("prompt"), PermissionMode::Plan);
        assert_eq!(next_permission_mode("plan"), PermissionMode::Auto);
        assert_eq!(next_permission_mode("weird"), PermissionMode::Prompt);
    }

    #[test]
    fn approvals_and_plan() {
        assert_eq!(
            op_json(&approval("r1", ReviewDecision::Approve, false)),
            json!({"type": "tool_approval", "id": "r1", "decision": "approve"})
        );
        assert_eq!(
            op_json(&approval("r2", ReviewDecision::ApproveForSession, true)),
            json!({"type": "hook_approval", "id": "r2", "decision": "approve_for_session"})
        );
        // `ReviewDecision::Deny` 是结构体变体，线格式为 `{"deny": {"reason": …}}`。
        assert_eq!(
            op_json(&approval(
                "r3",
                ReviewDecision::Deny {
                    reason: "危险".into()
                },
                false
            )),
            json!({"type": "tool_approval", "id": "r3", "decision": {"deny": {"reason": "危险"}}})
        );
        assert_eq!(
            op_json(&plan_approval("p1", PlanApprovalChoice::Revise)),
            json!({"type": "plan_approval", "id": "p1", "choice": "revise"})
        );
    }

    #[test]
    fn question_ask_user_and_mcp_responses() {
        let answers = ask_user_question_response(
            "q1",
            vec![Answer::single(0), Answer::default().with_custom("其它")],
        );
        assert_eq!(
            op_json(&answers),
            json!({"type": "ask_user_question_response", "id": "q1", "answers": {"answers": [
                {"selected": [0]}, {"selected": [], "custom": "其它"}
            ]}})
        );
        assert_eq!(
            op_json(&ask_user_input_response("u1", "")),
            json!({"type": "ask_user_input_response", "id": "u1", "text": ""})
        );
        assert_eq!(
            op_json(&mcp_elicitation_response(
                "m1",
                "accept",
                Some(json!({"repo": "zhu"}))
            )),
            json!({"type": "mcp_elicitation_response", "id": "m1", "action": "accept", "content": {"repo": "zhu"}})
        );
    }
}
