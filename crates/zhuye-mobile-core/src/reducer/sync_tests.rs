//! `SnapshotSync` 状态机测试：覆盖 S1（运行中会话历史保留、重连缓冲、本地发送去重与溢出回退）。

use zhuye_protocol::{
    AgentMessage, AgentMessageDelta, CustomEvent, EVENT_ID_NONE, Event, EventMsg, InteractionKind,
    InteractionOutcome, InteractionResolvedEvent, MessageRole, PermissionMode,
    PermissionModeChangedEvent, RolloutRecord, TurnId, TurnStartedEvent,
};

use super::sync::MAX_BUFFERED_EVENTS;
use super::{ChatItem, ChatModel, Role, SnapshotSync};
use crate::protocol::SessionSnapshot;

fn ev(seq: u64, msg: EventMsg) -> Event {
    Event {
        id: EVENT_ID_NONE.into(),
        seq,
        msg,
    }
}

fn user_record(text: &str) -> RolloutRecord {
    serde_json::from_value(serde_json::json!({
        "type": "message",
        "turn_id": "11111111-2222-4333-8444-555555555555",
        "role": "user",
        "content": text,
    }))
    .unwrap()
}

fn assistant_record(text: &str) -> RolloutRecord {
    serde_json::from_value(serde_json::json!({
        "type": "message",
        "turn_id": "11111111-2222-4333-8444-555555555555",
        "role": "assistant",
        "content": text,
    }))
    .unwrap()
}

fn snapshot_with_history(in_flight_text: Option<&str>) -> SessionSnapshot {
    SessionSnapshot {
        session_id: "s-1".into(),
        running: in_flight_text.is_some(),
        records: vec![user_record("历史提问"), assistant_record("历史回答")],
        in_flight_preview: in_flight_text.map(|text| {
            serde_json::json!({
                "user_text": "当前提问",
                "thinking_text": "",
                "assistant_text": text,
                "tool_calls": [],
            })
        }),
        ..Default::default()
    }
}

#[test]
fn reconnect_snapshot_keeps_history_and_replays_authoritative_events() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.begin_snapshot();

    // 快照在途期间收到同一回合 delta（已有 in_flight_preview，不应重复拼接）、权限变更与交互确认。
    let r1 = sync.on_event(
        &mut model,
        ev(
            1,
            EventMsg::AgentMessageDelta(AgentMessageDelta {
                delta: "半截".into(),
            }),
        ),
    );
    assert!(!r1.applied);
    sync.on_event(
        &mut model,
        ev(
            2,
            EventMsg::PermissionModeChanged(PermissionModeChangedEvent {
                from: PermissionMode::Auto,
                to: PermissionMode::Plan,
            }),
        ),
    );
    sync.on_event(
        &mut model,
        ev(
            3,
            EventMsg::InteractionResolved(InteractionResolvedEvent {
                request_id: "req-1".into(),
                kind: InteractionKind::AskUser,
                outcome: InteractionOutcome::Answered,
            }),
        ),
    );

    let snap = snapshot_with_history(Some("正在输出"));
    let out = sync.finish_snapshot(&mut model, &snap);
    assert!(out.applied);
    assert_eq!(out.resolved_ids, vec!["req-1"]);
    assert_eq!(model.permission_mode, "plan");
    // 历史记录未丢失，且同回合预览未被 delta 重复叠加。
    assert_eq!(model.items.len(), 4);
    assert_eq!(
        model.items[0],
        ChatItem::Message {
            role: Role::User,
            text: "历史提问".into()
        }
    );
    assert_eq!(
        model.items[3],
        ChatItem::Message {
            role: Role::Assistant,
            text: "正在输出".into()
        }
    );
}

#[test]
fn replays_deltas_when_in_flight_empty_or_after_new_turn() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.begin_snapshot();

    sync.on_event(
        &mut model,
        ev(
            1,
            EventMsg::AgentMessageDelta(AgentMessageDelta {
                delta: "旧".into()
            }),
        ),
    );
    sync.on_event(
        &mut model,
        ev(
            2,
            EventMsg::TurnStarted(TurnStartedEvent {
                turn_id: TurnId::new(),
                user_message_id: None,
            }),
        ),
    );
    sync.on_event(
        &mut model,
        ev(
            3,
            EventMsg::AgentMessageDelta(AgentMessageDelta {
                delta: "你".into()
            }),
        ),
    );
    sync.on_event(
        &mut model,
        ev(
            4,
            EventMsg::AgentMessageDelta(AgentMessageDelta {
                delta: "好".into()
            }),
        ),
    );
    assert_eq!(sync.buffered_len(), 3, "连续 delta 应就地合并");

    let snap = snapshot_with_history(Some("上轮预览"));
    sync.finish_snapshot(&mut model, &snap);
    assert_eq!(
        model.items.last(),
        Some(&ChatItem::Message {
            role: Role::Assistant,
            text: "你好".into()
        })
    );

    // 快照无 in_flight 预览时，缓冲的 delta 也应完整重放。
    sync.begin_snapshot();
    sync.on_event(
        &mut model,
        ev(
            5,
            EventMsg::AgentMessageDelta(AgentMessageDelta {
                delta: "首段".into(),
            }),
        ),
    );
    sync.finish_snapshot(&mut model, &snapshot_with_history(None));
    assert_eq!(
        model.items.last(),
        Some(&ChatItem::Message {
            role: Role::Assistant,
            text: "首段".into()
        })
    );
}

#[test]
fn preserves_unacknowledged_local_input_without_duplicating_echo() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.begin_snapshot();
    sync.note_local_input(&mut model, "我刚发的消息", false, "sub-1");
    sync.on_event(
        &mut model,
        ev(
            1,
            EventMsg::Custom(CustomEvent {
                kind: "zhuye.remote_user_input".into(),
                payload: serde_json::json!({
                    "submission_id": "sub-1",
                    "text": "我刚发的消息",
                    "is_steer": false,
                }),
            }),
        ),
    );

    sync.finish_snapshot(&mut model, &snapshot_with_history(None));
    let count = model
        .items
        .iter()
        .filter(|item| {
            matches!(
                item,
                ChatItem::Message {
                    role: Role::User,
                    text
                } if text == "我刚发的消息"
            )
        })
        .count();
    assert_eq!(count, 1, "本地乐观输入与回显合并后只应保留一条");
    assert_eq!(model.items.len(), 3);
}

#[test]
fn deduplicates_local_input_already_present_in_snapshot() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.begin_snapshot();
    sync.note_local_input(&mut model, "历史提问", false, "sub-2");
    sync.finish_snapshot(&mut model, &snapshot_with_history(None));
    let count = model
        .items
        .iter()
        .filter(|item| {
            matches!(
                item,
                ChatItem::Message {
                    role: Role::User,
                    text
                } if text == "历史提问"
            )
        })
        .count();
    assert_eq!(count, 1);
}

#[test]
fn abort_snapshot_flushes_buffered_events_in_order() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.begin_snapshot();
    sync.on_event(
        &mut model,
        ev(
            1,
            EventMsg::AgentMessage(AgentMessage {
                text: "快照失败也保留".into(),
            }),
        ),
    );
    let out = sync.abort_snapshot(&mut model);
    assert!(out.applied);
    assert!(!sync.is_buffering());
    assert_eq!(
        model.items.last(),
        Some(&ChatItem::Message {
            role: Role::Assistant,
            text: "快照失败也保留".into()
        })
    );
}

#[test]
fn buffer_overflow_flushes_instead_of_growing_unbounded() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.begin_snapshot();
    let mut saw_overflow = false;
    for i in 0..=MAX_BUFFERED_EVENTS {
        let out = sync.on_event(
            &mut model,
            ev(
                i as u64,
                EventMsg::AgentMessage(AgentMessage {
                    text: format!("msg-{i}"),
                }),
            ),
        );
        if out.overflowed {
            saw_overflow = true;
        }
    }
    assert!(saw_overflow);
    assert!(!sync.is_buffering());
    assert_eq!(model.items.len(), MAX_BUFFERED_EVENTS + 1);
}

#[test]
fn rollout_message_role_sanity() {
    let rec = user_record("ok");
    assert!(matches!(
        rec,
        RolloutRecord::Message {
            role: MessageRole::User,
            ..
        }
    ));
}
