//! 聊天模型归约测试：事件序列对齐 PWA `handleEvent` 的各分支与上游 `ws_tests.rs` 夹具。

use serde_json::json;
use zhuye_protocol::{
    AbortReason, AgentMessageDelta, ApprovalKind, ApprovalRequestEvent, ContentBlock,
    ContextCompactedEvent, ContextCompactedStrategy, CustomEvent, EVENT_ID_NONE, ErrorEvent, Event,
    EventMsg, InteractionKind, InteractionOutcome, InteractionResolvedEvent, PendingInteraction,
    PendingInteractionsEvent, PermissionMode, PermissionModeChangedEvent, RiskLevel,
    SessionTitleUpdatedEvent, ThinkingDelta, ThinkingDeltaKind, ThreadId, ToolCallBeginEvent,
    ToolCallEndEvent, ToolOutput, TurnAbortedEvent, TurnId,
};

use super::pending::PendingKind;
use super::{ChatItem, ChatModel, Role, ToolState};

fn ev(msg: EventMsg) -> Event {
    Event::new(EVENT_ID_NONE, msg)
}

fn messages(model: &ChatModel) -> Vec<(Role, &str)> {
    model
        .items
        .iter()
        .filter_map(|i| match i {
            ChatItem::Message { role, text } => Some((*role, text.as_str())),
            _ => None,
        })
        .collect()
}

#[test]
fn streaming_deltas_assemble_thinking_and_assistant_text() {
    let mut m = ChatModel::new();
    m.apply(&ev(EventMsg::TurnStarted(json_stub_turn())));
    assert!(m.running);

    m.apply(&ev(EventMsg::ThinkingDelta(ThinkingDelta {
        delta: "先想".into(),
        kind: ThinkingDeltaKind::Raw,
    })));
    m.apply(&ev(EventMsg::ThinkingDelta(ThinkingDelta {
        delta: "一想".into(),
        kind: ThinkingDeltaKind::Raw,
    })));
    m.apply(&ev(EventMsg::AgentMessageDelta(AgentMessageDelta {
        delta: "你".into(),
    })));
    m.apply(&ev(EventMsg::AgentMessageDelta(AgentMessageDelta {
        delta: "好".into(),
    })));
    assert_eq!(
        m.items[0],
        ChatItem::Thinking {
            text: "先想一想".into()
        }
    );
    assert_eq!(
        m.items[1],
        ChatItem::Message {
            role: Role::Assistant,
            text: "你好".into()
        }
    );

    // 重试：清空流式缓冲后重新输出，最终以非流式消息定稿。
    m.apply(&ev(EventMsg::AgentMessageReset(
        zhuye_protocol::AgentMessageResetEvent {
            reason_code: "reset".into(),
            retry_in_ms: 0,
        },
    )));
    assert_eq!(
        m.items[0],
        ChatItem::Thinking {
            text: String::new()
        }
    );
    assert_eq!(
        m.items[1],
        ChatItem::Message {
            role: Role::Assistant,
            text: String::new()
        }
    );
    m.apply(&ev(EventMsg::AgentMessage(zhuye_protocol::AgentMessage {
        text: "最终答案".into(),
    })));
    assert_eq!(
        m.items[1],
        ChatItem::Message {
            role: Role::Assistant,
            text: "最终答案".into()
        }
    );

    m.apply(&ev(EventMsg::TurnComplete(
        zhuye_protocol::TurnCompleteEvent {
            turn_id: TurnId::new(),
            usage: Default::default(),
            status: zhuye_protocol::TurnStatus::Success,
        },
    )));
    assert!(!m.running);
}

fn json_stub_turn() -> zhuye_protocol::TurnStartedEvent {
    zhuye_protocol::TurnStartedEvent {
        turn_id: TurnId::new(),
        user_message_id: None,
    }
}

#[test]
fn tool_call_lifecycle_updates_single_item() {
    let mut m = ChatModel::new();
    m.apply(&ev(EventMsg::ToolCallBegin(ToolCallBeginEvent {
        call_id: "c1".into(),
        tool_name: "bash".into(),
        args: json!({"cmd": "ls"}),
        child_id: None,
    })));
    m.apply(&ev(EventMsg::ToolCallOutputDelta(
        zhuye_protocol::ToolCallOutputDeltaEvent {
            call_id: "c1".into(),
            delta: "a.txt".into(),
            is_stderr: false,
        },
    )));
    m.apply(&ev(EventMsg::ToolCallEnd(ToolCallEndEvent {
        call_id: "c1".into(),
        output: ToolOutput {
            content: vec![ContentBlock::text("a.txt\nb.txt")],
            is_error: false,
            metadata: json!({}),
            elapsed_ms: 12,
        },
        is_error: false,
        elapsed_ms: 12,
        child_id: None,
        args: None,
    })));
    assert_eq!(m.items.len(), 1);
    let ChatItem::ToolCall {
        tool_name,
        args,
        output,
        state,
        is_error,
        elapsed_ms,
        ..
    } = &m.items[0]
    else {
        panic!("expected tool call");
    };
    assert_eq!(tool_name, "bash");
    assert!(args.contains("\"cmd\": \"ls\""));
    assert_eq!(output, "a.txt\nb.txt");
    assert_eq!(*state, ToolState::Done);
    assert!(!*is_error);
    assert_eq!(*elapsed_ms, Some(12));
}

#[test]
fn pending_cards_add_resolve_and_replace() {
    let mut m = ChatModel::new();
    m.apply(&ev(EventMsg::ApprovalRequest(ApprovalRequestEvent {
        request_id: "r1".into(),
        kind: ApprovalKind::Tool {
            tool_name: "bash".into(),
            args: json!({"cmd": "rm -rf x"}),
        },
        risk: RiskLevel::High,
        source_role: None,
        source_session_id: None,
    })));
    assert_eq!(m.pending.len(), 1);
    assert!(matches!(
        &m.pending[0].kind,
        PendingKind::Approval {
            hook: false,
            risk: RiskLevel::High,
            ..
        }
    ));

    // 同 id 再次到达（如 plan_ready 覆盖 plan_request）应替换而非追加。
    m.apply(&ev(EventMsg::ApprovalRequest(ApprovalRequestEvent {
        request_id: "r1".into(),
        kind: ApprovalKind::Hook {
            hook_name: "guard".into(),
            decision_preview: "deny: matched".into(),
        },
        risk: RiskLevel::Low,
        source_role: None,
        source_session_id: None,
    })));
    assert_eq!(m.pending.len(), 1);
    assert!(matches!(
        &m.pending[0].kind,
        PendingKind::Approval { hook: true, .. }
    ));

    m.apply(&ev(EventMsg::InteractionResolved(
        InteractionResolvedEvent {
            request_id: "r1".into(),
            kind: InteractionKind::Hook {
                hook_name: "guard".into(),
            },
            outcome: InteractionOutcome::Answered,
        },
    )));
    assert!(m.pending.is_empty());

    m.apply(&ev(EventMsg::PendingInteractions(
        PendingInteractionsEvent {
            session_id: ThreadId::new(),
            interactions: vec![PendingInteraction {
                request_id: "q9".into(),
                kind: InteractionKind::AskUser,
                summary: "继续？".into(),
                created_at_ms: 0,
                expires_at_ms: None,
                payload: json!({"prompt": "继续？", "secret": true, "placeholder": "请输入"}),
            }],
        },
    )));
    assert_eq!(m.pending.len(), 1);
    assert_eq!(m.pending("q9").unwrap().summary, "继续？");
    assert!(matches!(
        &m.pending[0].kind,
        PendingKind::AskUser { secret: true, placeholder: Some(p), .. } if p == "请输入"
    ));
}

#[test]
fn remote_user_input_is_deduplicated() {
    let mut m = ChatModel::new();
    let echo = |id: &str| {
        ev(EventMsg::Custom(CustomEvent {
            kind: "zhuye.remote_user_input".into(),
            payload: json!({"text": "你好", "submission_id": id}),
        }))
    };
    m.apply(&echo("s1"));
    m.apply(&echo("s1"));
    assert_eq!(messages(&m), vec![(Role::User, "你好")]);

    m.note_user_input("第二条", false, "s2");
    m.apply(&echo("s2"));
    assert_eq!(
        messages(&m),
        vec![(Role::User, "你好"), (Role::User, "第二条")]
    );

    m.note_user_input("补充", true, "s3");
    assert_eq!(messages(&m).pop(), Some((Role::User, "[引导] 补充")));
}

#[test]
fn errors_notices_mode_and_title() {
    let mut m = ChatModel::new();
    m.apply(&ev(EventMsg::Error(ErrorEvent {
        code: "remote_write_disabled".into(),
        message: "当前桌面端已关闭远程写入与交互权限".into(),
        details: None,
    })));
    m.apply(&ev(EventMsg::ContextCompacted(ContextCompactedEvent {
        strategy: ContextCompactedStrategy::Noop,
        removed_messages: 4,
        before_tokens: 0,
        after_tokens: 0,
    })));
    m.apply(&ev(EventMsg::TurnAborted(TurnAbortedEvent {
        turn_id: TurnId::new(),
        reason: AbortReason::UserInterrupt,
    })));
    assert!(matches!(&m.items[0], ChatItem::Error { code, .. } if code == "remote_write_disabled"));
    assert!(matches!(&m.items[1], ChatItem::Notice { text } if text.contains('4')));
    assert!(matches!(&m.items[2], ChatItem::Notice { text } if text.contains("用户中断")));

    m.apply(&ev(EventMsg::PermissionModeChanged(
        PermissionModeChangedEvent {
            from: PermissionMode::Auto,
            to: PermissionMode::Plan,
        },
    )));
    m.apply(&ev(EventMsg::SessionTitleUpdated(
        SessionTitleUpdatedEvent {
            session_id: ThreadId::new(),
            title: "新标题".into(),
            source: zhuye_protocol::SessionTitleSource::User,
        },
    )));
    assert_eq!(m.permission_mode, "plan");
    assert_eq!(m.title.as_deref(), Some("新标题"));
}

#[test]
fn snapshot_replaces_content_and_resumes_in_flight_streaming() {
    let mut m = ChatModel::new();
    m.note_user_input("旧内容", false, "old");
    let snap = zhuye_protocol_types_snapshot();
    m.apply_snapshot(&snap);

    assert_eq!(
        m.session_id.as_deref(),
        Some("11111111-2222-4333-8444-555555555555")
    );
    assert!(m.running);
    assert_eq!(m.permission_mode, "prompt");
    assert_eq!(m.title.as_deref(), Some("后台任务"));
    assert_eq!(
        messages(&m),
        vec![
            (Role::User, "帮我重构"),
            (Role::Assistant, "好的，开始"),
            (Role::User, "继续"),
            (Role::Assistant, "正在"),
        ]
    );
    // 顺序：记录 2 条消息 → 在途用户输入 → 在途思考 → 在途助手输出 → 在途工具调用。
    assert!(matches!(&m.items[3], ChatItem::Thinking { .. }));
    assert!(
        matches!(&m.items[5], ChatItem::ToolCall { tool_name, state: ToolState::Running, .. } if tool_name == "read")
    );

    // 在途助手消息仍是流式槽位：后续增量直接续写，而不是另起一条。
    m.apply(&ev(EventMsg::AgentMessageDelta(AgentMessageDelta {
        delta: "处理".into(),
    })));
    assert_eq!(messages(&m).pop(), Some((Role::Assistant, "正在处理")));
}

#[test]
fn touched_reports_only_rows_rewritten_in_place() {
    let mut m = ChatModel::new();
    m.apply(&ev(EventMsg::TurnStarted(json_stub_turn())));
    m.apply(&ev(EventMsg::ThinkingDelta(ThinkingDelta {
        delta: "想".into(),
        kind: ThinkingDeltaKind::Raw,
    })));
    // 新建思考槽位：行数 +1，就地改写集合为空（界面只需 append）。
    assert!(m.drain_touched().is_empty());

    m.apply(&ev(EventMsg::AgentMessageDelta(AgentMessageDelta {
        delta: "答".into(),
    })));
    assert!(m.drain_touched().is_empty());
    // 摘要只描述最近一次变更：两条流式消息各自被续写时各报一次自己的行。
    m.apply(&ev(EventMsg::ThinkingDelta(ThinkingDelta {
        delta: "更多".into(),
        kind: ThinkingDeltaKind::Raw,
    })));
    assert_eq!(m.drain_touched(), vec![0]);
    m.apply(&ev(EventMsg::AgentMessageDelta(AgentMessageDelta {
        delta: "复".into(),
    })));
    assert_eq!(m.drain_touched(), vec![1]);
    // 重置事件同时清空思考与助手两条流式消息：这两行都被报出。
    m.apply(&ev(EventMsg::AgentMessageReset(
        zhuye_protocol::AgentMessageResetEvent {
            reason_code: "retry".into(),
            retry_in_ms: 0,
        },
    )));
    assert_eq!(m.drain_touched(), vec![0, 1]);
    // 取走后清空，不会被下一次变更重复上报。
    m.apply(&ev(EventMsg::TurnComplete(
        zhuye_protocol::TurnCompleteEvent {
            turn_id: TurnId::new(),
            usage: Default::default(),
            status: zhuye_protocol::TurnStatus::Success,
        },
    )));
    assert!(m.drain_touched().is_empty());
}

#[test]
fn agent_message_closes_stream_slot_for_next_delta() {
    let mut m = ChatModel::new();
    m.apply(&ev(EventMsg::AgentMessageDelta(AgentMessageDelta {
        delta: "第一段".into(),
    })));
    m.apply(&ev(EventMsg::AgentMessage(zhuye_protocol::AgentMessage {
        text: "第一段完整".into(),
    })));
    m.apply(&ev(EventMsg::AgentMessageDelta(AgentMessageDelta {
        delta: "第二段".into(),
    })));
    assert_eq!(
        messages(&m),
        vec![(Role::Assistant, "第一段完整"), (Role::Assistant, "第二段"),]
    );
}

#[test]
fn tool_begin_updates_existing_slot_and_turn_complete_finishes_running_tools() {
    let mut m = ChatModel::new();
    m.apply(&ev(EventMsg::ToolCallBegin(ToolCallBeginEvent {
        call_id: "c1".into(),
        tool_name: "read".into(),
        args: json!({"path": "a.rs"}),
        child_id: None,
    })));
    m.apply(&ev(EventMsg::ToolCallBegin(ToolCallBeginEvent {
        call_id: "c1".into(),
        tool_name: "read_file".into(),
        args: json!({"path": "b.rs"}),
        child_id: None,
    })));
    assert_eq!(m.items.len(), 1);
    m.apply(&ev(EventMsg::TurnComplete(
        zhuye_protocol::TurnCompleteEvent {
            turn_id: TurnId::new(),
            usage: Default::default(),
            status: zhuye_protocol::TurnStatus::Success,
        },
    )));
    assert!(matches!(
        &m.items[0],
        ChatItem::ToolCall { tool_name, state: ToolState::Done, .. } if tool_name == "read_file"
    ));
}

#[test]
fn remote_steer_echo_adds_steer_prefix() {
    let mut m = ChatModel::new();
    m.apply(&ev(EventMsg::Custom(zhuye_protocol::CustomEvent {
        kind: "zhuye.remote_user_input".into(),
        payload: json!({"text": "改用方案 B", "submission_id": "s-steer", "is_steer": true}),
    })));
    assert_eq!(messages(&m), vec![(Role::User, "[引导] 改用方案 B")]);
}

#[test]
fn snapshot_clears_title_when_missing_and_skips_lone_in_flight_user_text() {
    let mut m = ChatModel::new();
    m.title = Some("旧标题".into());
    let snap: crate::protocol::SessionSnapshot = serde_json::from_value(json!({
        "session_id": "s2",
        "title": null,
        "running": true,
        "records": [{"type": "message", "turn_id": "11111111-2222-4333-8444-555555555555", "role": "user", "content": "问题"}],
        "pending_interactions": [],
        "in_flight_preview": {"user_text": "问题", "thinking_text": "", "assistant_text": "", "tool_calls": []}
    }))
    .unwrap();
    m.apply_snapshot(&snap);
    assert_eq!(m.title, None);
    assert_eq!(messages(&m), vec![(Role::User, "问题")]);
}

fn zhuye_protocol_types_snapshot() -> crate::protocol::SessionSnapshot {
    serde_json::from_value(json!({
        "session_id": "11111111-2222-4333-8444-555555555555",
        "title": "后台任务",
        "slot": "background",
        "workspace": "/w",
        "model": "gpt",
        "running": true,
        "permission_mode": "prompt",
        "records": [
            {"type": "message", "turn_id": "11111111-2222-4333-8444-555555555555", "role": "user", "content": "帮我重构"},
            {"type": "message", "turn_id": "11111111-2222-4333-8444-555555555555", "role": "assistant",
             "content": [{"type": "text", "text": "好的，开始"}]},
            {"type": "message", "turn_id": "11111111-2222-4333-8444-555555555555", "role": "tool", "content": "ignored"}
        ],
        "pending_interactions": [],
        "in_flight_preview": {
            "user_text": "继续", "thinking_text": "思考中", "assistant_text": "正在",
            "tool_calls": [{"call_id": "c9", "tool_name": "read", "done": false, "is_error": false}]
        }
    }))
    .unwrap()
}

#[test]
fn snapshot_restores_approval_risk_level() {
    use crate::reducer::pending::{PendingCard, PendingKind};
    let tool_pending = zhuye_protocol::PendingInteraction {
        request_id: "r-tool".into(),
        kind: zhuye_protocol::InteractionKind::Tool {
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

    let hook_pending = zhuye_protocol::PendingInteraction {
        request_id: "r-hook".into(),
        kind: zhuye_protocol::InteractionKind::Hook {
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
    let legacy = zhuye_protocol::PendingInteraction {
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
    use crate::reducer::pending::{PendingCard, PendingKind};
    let mcp_pending = zhuye_protocol::PendingInteraction {
        request_id: "elicit-1".into(),
        kind: zhuye_protocol::InteractionKind::McpElicitation {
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
            kind: zhuye_protocol::McpElicitationKind::Link { ref url },
        } if server == "demo" && message == "请授权外部链接" && url == "https://example.com"
    ));

    // 缺少合法 kind 载荷时降级为 Opaque，不 panic。
    let broken = zhuye_protocol::PendingInteraction {
        payload: serde_json::json!({"server": "demo"}),
        ..mcp_pending
    };
    let card = PendingCard::from_snapshot(&broken);
    assert!(matches!(card.kind, PendingKind::Opaque { .. }));
}
