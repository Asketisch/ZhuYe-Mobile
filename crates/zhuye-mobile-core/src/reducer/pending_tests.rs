//! 挂起交互卡片快照恢复测试：覆盖审批风险等级与 MCP 征询卡片解码。

use zhuye_protocol::{InteractionKind, McpElicitationKind, PendingInteraction, RiskLevel};

use super::pending::{PendingCard, PendingKind};

#[test]
fn snapshot_restores_approval_risk_level() {
    let tool_pending = PendingInteraction {
        request_id: "r-tool".into(),
        kind: InteractionKind::Tool {
            tool_name: "bash".into(),
        },
        summary: "bash: rm -rf tmp".into(),
        created_at_ms: 1,
        expires_at_ms: None,
        payload: serde_json::json!({
            "tool_name": "bash",
            "args": {"command": "rm -rf tmp"},
            "risk": "high"
        }),
    };
    let card = PendingCard::from_snapshot(&tool_pending);
    assert!(matches!(
        card.kind,
        PendingKind::Approval {
            hook: false,
            risk: RiskLevel::High,
            ..
        }
    ));

    let hook_pending = PendingInteraction {
        request_id: "r-hook".into(),
        kind: InteractionKind::Hook {
            hook_name: "guard".into(),
        },
        summary: "guard".into(),
        created_at_ms: 2,
        expires_at_ms: None,
        payload: serde_json::json!({
            "hook_name": "guard",
            "decision_preview": "allow",
            "risk": "medium"
        }),
    };
    let card = PendingCard::from_snapshot(&hook_pending);
    assert!(matches!(
        card.kind,
        PendingKind::Approval {
            hook: true,
            risk: RiskLevel::Medium,
            ..
        }
    ));

    // 旧版服务端未带 risk 字段时仍可安全反序列化回落默认值。
    let legacy = PendingInteraction {
        payload: serde_json::json!({"tool_name": "read", "args": {}}),
        ..tool_pending
    };
    let card = PendingCard::from_snapshot(&legacy);
    assert!(matches!(
        card.kind,
        PendingKind::Approval {
            risk,
            ..
        } if risk == RiskLevel::default()
    ));
}

#[test]
fn snapshot_restores_mcp_elicitation_card() {
    let mcp_pending = PendingInteraction {
        request_id: "elicit-1".into(),
        kind: InteractionKind::McpElicitation {
            server: "demo".into(),
        },
        summary: "请授权".into(),
        created_at_ms: 3,
        expires_at_ms: None,
        payload: serde_json::json!({
            "server": "demo",
            "message": "请授权外部链接",
            "kind": {"type": "link", "url": "https://example.com"}
        }),
    };
    let card = PendingCard::from_snapshot(&mcp_pending);
    assert!(matches!(
        card.kind,
        PendingKind::McpElicitation {
            ref server,
            ref message,
            kind: McpElicitationKind::Link { ref url },
        } if server == "demo" && message == "请授权外部链接" && url == "https://example.com"
    ));

    // 缺少合法 kind 载荷时降级为 Opaque，不 panic。
    let broken = PendingInteraction {
        payload: serde_json::json!({"server": "demo"}),
        ..mcp_pending
    };
    let card = PendingCard::from_snapshot(&broken);
    assert!(matches!(card.kind, PendingKind::Opaque { .. }));
}
