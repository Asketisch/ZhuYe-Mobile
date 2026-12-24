//! 裁剪快照去重与事件流落后通知（N8 / N9 / N10）的单元测试。

use zhuye_protocol::{EVENT_ID_NONE, ErrorEvent, Event, EventMsg, RolloutRecord};

use super::{ChatItem, ChatModel, Role, SnapshotSync, is_stream_lagged_event};
use crate::protocol::SessionSnapshot;

fn user_rec(text: &str) -> RolloutRecord {
    serde_json::from_value(serde_json::json!({
        "type": "message",
        "turn_id": "11111111-2222-4333-8444-555555555555",
        "role": "user",
        "content": text,
    }))
    .unwrap()
}

fn assistant_rec(text: &str) -> RolloutRecord {
    serde_json::from_value(serde_json::json!({
        "type": "message",
        "turn_id": "11111111-2222-4333-8444-555555555555",
        "role": "assistant",
        "content": text,
    }))
    .unwrap()
}

fn truncated_snap(records: Vec<RolloutRecord>) -> SessionSnapshot {
    SessionSnapshot {
        session_id: "s-trunc".into(),
        records_truncated: true,
        records,
        ..Default::default()
    }
}

fn count_user(model: &ChatModel, target: &str) -> usize {
    model
        .items
        .iter()
        .filter(|item| {
            matches!(
                item,
                ChatItem::Message {
                    role: Role::User,
                    text,
                } if text == target
            )
        })
        .count()
}

#[test]
fn truncated_head_drop_does_not_duplicate_newly_persisted_phrase() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();

    // 初次快照已有 2 条「继续」（头部一条旧的，尾部一条最近的）。
    let snap_1 = truncated_snap(vec![
        user_rec("继续"),
        assistant_rec("答1"),
        user_rec("问题A"),
        assistant_rec("答2"),
        user_rec("继续"),
        assistant_rec("答3"),
    ]);
    sync.finish_snapshot(&mut model, &snap_1);
    assert!(model.records_truncated);
    assert_eq!(model.truncated_loaded_count, 6);
    assert_eq!(count_user(&model, "继续"), 2);

    // 用户再次发送「继续」，此时服务端裁掉了最前面的旧「继续」并收录了新的「继续」。
    sync.begin_snapshot();
    sync.note_local_input(&mut model, "继续", false, "sub-new");
    let snap_2 = truncated_snap(vec![
        assistant_rec("答1"),
        user_rec("问题A"),
        assistant_rec("答2"),
        user_rec("继续"),
        assistant_rec("答3"),
        user_rec("继续"),
    ]);
    sync.finish_snapshot(&mut model, &snap_2);
    // 锚点后已有新「继续」，不应再补一条乐观气泡（否则会变 3 条）。
    assert_eq!(count_user(&model, "继续"), 2);
}

#[test]
fn truncated_stale_snapshot_keeps_pending_duplicate_phrase() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();

    let snap_1 = truncated_snap(vec![
        user_rec("问题A"),
        assistant_rec("答1"),
        user_rec("继续"),
        assistant_rec("答2"),
    ]);
    sync.finish_snapshot(&mut model, &snap_1);

    // 发送第 2 条「继续」后拿到的仍是旧快照（末尾已有旧「继续」+「答2」）。
    sync.begin_snapshot();
    sync.note_local_input(&mut model, "继续", false, "sub-2");
    sync.finish_snapshot(&mut model, &snap_1);
    assert_eq!(
        count_user(&model, "继续"),
        2,
        "旧快照不应误删尚未入盘的新消息"
    );

    // 伴随助手新回复一并入快照后应正确确认，不重复。
    let snap_2 = truncated_snap(vec![
        user_rec("问题A"),
        assistant_rec("答1"),
        user_rec("继续"),
        assistant_rec("答2"),
        user_rec("继续"),
        assistant_rec("答3"),
    ]);
    sync.begin_snapshot();
    sync.finish_snapshot(&mut model, &snap_2);
    assert_eq!(count_user(&model, "继续"), 2);
}

#[test]
fn truncated_rapid_duplicate_sends_reconcile_by_anchor_ordinal() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    let base = vec![
        user_rec("开场"),
        assistant_rec("收到"),
        user_rec("好的"),
        assistant_rec("继续吗"),
    ];
    sync.finish_snapshot(&mut model, &truncated_snap(base.clone()));

    sync.begin_snapshot();
    sync.note_local_input(&mut model, "好的", false, "sub-1");
    sync.note_local_input(&mut model, "好的", false, "sub-2");

    // 仅第 1 条入快照，第 2 条仍待确认。
    let mut one_in = base.clone();
    one_in.push(user_rec("好的"));
    sync.finish_snapshot(&mut model, &truncated_snap(one_in));
    assert_eq!(count_user(&model, "好的"), 3);

    // 两条都入快照后总量仍为 3（旧 1 + 新 2）。
    let mut both_in = base;
    both_in.push(user_rec("好的"));
    both_in.push(user_rec("好的"));
    sync.begin_snapshot();
    sync.finish_snapshot(&mut model, &truncated_snap(both_in));
    assert_eq!(count_user(&model, "好的"), 3);
}

#[test]
fn truncated_evicted_anchor_drops_stale_local_bubble() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.finish_snapshot(
        &mut model,
        &truncated_snap(vec![user_rec("旧问题"), assistant_rec("旧答")]),
    );
    sync.begin_snapshot();
    sync.note_local_input(&mut model, "很久前的发送", false, "sub-old");

    // 后续推进了大量消息，旧锚点已不在窗口内。
    sync.finish_snapshot(
        &mut model,
        &truncated_snap(vec![user_rec("新问题"), assistant_rec("新答")]),
    );
    assert_eq!(count_user(&model, "很久前的发送"), 0);
}

#[test]
fn lag_error_codes_are_recognized_and_rendered_as_notice() {
    for code in ["stream_lagged", "event_stream_lagged"] {
        let ev = Event {
            id: EVENT_ID_NONE.into(),
            seq: 0,
            msg: EventMsg::Error(ErrorEvent {
                code: code.into(),
                message: "lagged".into(),
                details: None,
            }),
        };
        assert!(is_stream_lagged_event(&ev), "{code}");
        let mut model = ChatModel::new();
        model.apply(&ev);
        assert!(
            matches!(model.items.last(), Some(ChatItem::Notice { text }) if text.contains("重新同步")),
            "{code}: {:?}",
            model.items.last()
        );
    }

    let normal_err = Event {
        id: EVENT_ID_NONE.into(),
        seq: 0,
        msg: EventMsg::Error(ErrorEvent {
            code: "internal_error".into(),
            message: "boom".into(),
            details: None,
        }),
    };
    assert!(!is_stream_lagged_event(&normal_err));
    let mut model = ChatModel::new();
    model.apply(&normal_err);
    assert!(matches!(model.items.last(), Some(ChatItem::Error { .. })));
}
