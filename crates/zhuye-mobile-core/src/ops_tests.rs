//! `ops` 单元测：校验全部 `Submission` 构造器的线格式与权限模式循环。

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
