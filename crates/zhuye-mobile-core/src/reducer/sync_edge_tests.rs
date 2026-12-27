//! `SnapshotSync` 边界测试：旧流式槽位关闭后的增量重放、以及空输入不污染锚点 cutoff。

use zhuye_protocol::{
    AgentMessage, AgentMessageDelta, ContentBlock, EVENT_ID_NONE, Event, EventMsg, RolloutRecord,
    ThinkingDelta, ThinkingDeltaKind, ToolCallEndEvent, ToolOutput,
};

use super::{ChatItem, ChatModel, Role, SnapshotSync};
use crate::protocol::SessionSnapshot;

fn ev(seq: u64, msg: EventMsg) -> Event {
    Event {
        id: EVENT_ID_NONE.into(),
        seq,
        msg,
    }
}

fn msg_record(role: &str, text: &str) -> RolloutRecord {
    serde_json::from_value(serde_json::json!({
        "type": "message",
        "turn_id": "11111111-2222-4333-8444-555555555555",
        "role": role,
        "content": text,
    }))
    .unwrap()
}

fn tool_end_ev(seq: u64, call_id: &str) -> Event {
    ev(
        seq,
        EventMsg::ToolCallEnd(ToolCallEndEvent {
            call_id: call_id.into(),
            output: ToolOutput {
                content: vec![ContentBlock::text("done")],
                is_error: false,
                metadata: serde_json::json!({}),
                elapsed_ms: 12,
            },
            is_error: false,
            elapsed_ms: 12,
            child_id: None,
            args: None,
        }),
    )
}

#[test]
fn replay_resumes_deltas_after_agent_message_closes_old_slot() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.begin_snapshot();
    sync.on_event(
        &mut model,
        ev(
            1,
            EventMsg::AgentMessageDelta(AgentMessageDelta {
                delta: "旧尾".into(),
            }),
        ),
    );
    sync.on_event(
        &mut model,
        ev(
            2,
            EventMsg::AgentMessage(AgentMessage {
                text: "旧段完整".into(),
            }),
        ),
    );
    sync.on_event(
        &mut model,
        ev(
            3,
            EventMsg::AgentMessageDelta(AgentMessageDelta {
                delta: "新段内容".into(),
            }),
        ),
    );

    let snap = SessionSnapshot {
        session_id: "s-1".into(),
        running: true,
        in_flight_preview: Some(serde_json::json!({
            "user_text": "提问",
            "thinking_text": "",
            "assistant_text": "旧段",
            "tool_calls": [],
        })),
        ..Default::default()
    };
    sync.finish_snapshot(&mut model, &snap);

    assert!(model.items.contains(&ChatItem::Message {
        role: Role::Assistant,
        text: "旧段完整".into(),
    }));
    assert_eq!(
        model.items.last(),
        Some(&ChatItem::Message {
            role: Role::Assistant,
            text: "新段内容".into(),
        })
    );
}

#[test]
fn replay_resumes_msg_and_thinking_deltas_after_tool_call_end() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.begin_snapshot();
    sync.on_event(
        &mut model,
        ev(
            1,
            EventMsg::AgentMessageDelta(AgentMessageDelta {
                delta: "旧尾".into(),
            }),
        ),
    );
    sync.on_event(&mut model, tool_end_ev(2, "c-1"));
    sync.on_event(
        &mut model,
        ev(
            3,
            EventMsg::ThinkingDelta(ThinkingDelta {
                delta: "新思考".into(),
                kind: ThinkingDeltaKind::Raw,
            }),
        ),
    );
    sync.on_event(
        &mut model,
        ev(
            4,
            EventMsg::AgentMessageDelta(AgentMessageDelta {
                delta: "工具后回复".into(),
            }),
        ),
    );

    let snap = SessionSnapshot {
        session_id: "s-2".into(),
        running: true,
        in_flight_preview: Some(serde_json::json!({
            "user_text": "提问",
            "thinking_text": "",
            "assistant_text": "工具前",
            "tool_calls": [{"call_id": "c-1", "tool_name": "ls", "done": false, "is_error": false}],
        })),
        ..Default::default()
    };
    sync.finish_snapshot(&mut model, &snap);

    assert!(
        model
            .items
            .iter()
            .any(|i| matches!(i, ChatItem::Thinking { text } if text == "新思考")),
        "工具结束后新的思考增量不应被跳过：{:?}",
        model.items
    );
    assert_eq!(
        model.items.last(),
        Some(&ChatItem::Message {
            role: Role::Assistant,
            text: "工具后回复".into(),
        })
    );
}

#[test]
fn empty_local_input_does_not_freeze_anchor_cutoff() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    let base = SessionSnapshot {
        session_id: "s-3".into(),
        records: vec![
            msg_record("user", "早期提问"),
            msg_record("assistant", "早期回答"),
        ],
        ..Default::default()
    };
    sync.finish_snapshot(&mut model, &base);

    // 空白输入不应写入 local_indices，否则会把后续权威消息挡在锚点 cutoff 之外。
    sync.note_local_input(&mut model, "   ", false, "sub-empty");
    sync.on_event(
        &mut model,
        ev(
            1,
            EventMsg::AgentMessage(AgentMessage {
                text: "权威一".into(),
            }),
        ),
    );
    sync.on_event(
        &mut model,
        ev(
            2,
            EventMsg::AgentMessage(AgentMessage {
                text: "权威二".into(),
            }),
        ),
    );
    sync.on_event(
        &mut model,
        ev(
            3,
            EventMsg::AgentMessage(AgentMessage {
                text: "权威三".into(),
            }),
        ),
    );
    sync.on_event(
        &mut model,
        ev(
            4,
            EventMsg::AgentMessage(AgentMessage {
                text: "权威四".into(),
            }),
        ),
    );

    sync.begin_snapshot();
    sync.note_local_input(&mut model, "待确认发送", false, "sub-real");

    // 裁剪窗口已挤掉早期消息，只保留空白输入之后的 4 条权威消息。
    let truncated = SessionSnapshot {
        session_id: "s-3".into(),
        records_truncated: true,
        records: vec![
            msg_record("assistant", "权威一"),
            msg_record("assistant", "权威二"),
            msg_record("assistant", "权威三"),
            msg_record("assistant", "权威四"),
        ],
        ..Default::default()
    };
    sync.finish_snapshot(&mut model, &truncated);
    assert!(
        model.items.contains(&ChatItem::Message {
            role: Role::User,
            text: "待确认发送".into(),
        }),
        "锚点未被空白输入冻结时应保留待确认发送气泡：{:?}",
        model.items
    );
}
