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

#[test]
fn coalesce_delta_respects_per_item_and_total_byte_budgets() {
    use super::sync::{MAX_BUFFERED_BYTES, MAX_BUFFERED_DELTA_BYTES};
    use zhuye_protocol::AgentMessageDelta;

    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.begin_snapshot();
    let chunk = "a".repeat(MAX_BUFFERED_DELTA_BYTES / 2 + 16);
    for seq in 0..2 {
        let out = sync.on_event(
            &mut model,
            Event {
                id: EVENT_ID_NONE.into(),
                seq,
                msg: EventMsg::AgentMessageDelta(AgentMessageDelta {
                    delta: chunk.clone(),
                }),
            },
        );
        assert!(!out.overflowed);
    }
    // 超过单条上限时应拆成新项而不是无限拼入队尾。
    assert_eq!(sync.buffered_len(), 2);
    assert_eq!(sync.buffered_bytes(), chunk.len() * 2);

    // 超过总字节上限时应自动 flush 并退出缓冲态。
    let huge = "b".repeat(MAX_BUFFERED_BYTES);
    let out = sync.on_event(
        &mut model,
        Event {
            id: EVENT_ID_NONE.into(),
            seq: 2,
            msg: EventMsg::AgentMessageDelta(AgentMessageDelta { delta: huge }),
        },
    );
    assert!(out.overflowed);
    assert!(!sync.is_buffering());
    assert_eq!(sync.buffered_bytes(), 0);
}

#[test]
fn chat_model_caps_streaming_text_and_tool_deltas_on_utf8_boundaries() {
    use super::chat_model::{
        MAX_STREAM_TEXT_BYTES, MAX_TOOL_STREAM_BYTES, STREAM_TRUNCATED_SUFFIX,
    };
    use zhuye_protocol::{
        AgentMessageDelta, ToolCallArgsDeltaEvent, ToolCallBeginEvent, ToolCallOutputDeltaEvent,
    };

    let mut model = ChatModel::new();
    // 3 字节汉字「你」连续追加至超限，必须保持合法 UTF-8 且附加截断尾标。
    let big_zh = "你".repeat(MAX_STREAM_TEXT_BYTES / 3 + 128);
    model.apply(&Event {
        id: EVENT_ID_NONE.into(),
        seq: 1,
        msg: EventMsg::AgentMessageDelta(AgentMessageDelta { delta: big_zh }),
    });
    match &model.items[0] {
        ChatItem::Message { text, .. } => {
            assert!(text.ends_with(STREAM_TRUNCATED_SUFFIX));
            assert!(text.len() <= MAX_STREAM_TEXT_BYTES);
        }
        other => panic!("expected message, got {other:?}"),
    }
    // 截断后继续追加不再改变内容，也不重复附加尾标。
    let after_first = model.items[0].clone();
    model.apply(&Event {
        id: EVENT_ID_NONE.into(),
        seq: 2,
        msg: EventMsg::AgentMessageDelta(AgentMessageDelta {
            delta: "后续".into(),
        }),
    });
    assert_eq!(model.items[0], after_first);

    // 工具参数与输出增量同样受 MAX_TOOL_STREAM_BYTES 上限保护。
    model.apply(&Event {
        id: EVENT_ID_NONE.into(),
        seq: 3,
        msg: EventMsg::ToolCallBegin(ToolCallBeginEvent {
            call_id: "c-cap".into(),
            tool_name: "bash".into(),
            args: serde_json::Value::Null,
            child_id: None,
        }),
    });
    let big_tool = "界".repeat(MAX_TOOL_STREAM_BYTES / 3 + 64);
    model.apply(&Event {
        id: EVENT_ID_NONE.into(),
        seq: 4,
        msg: EventMsg::ToolCallArgsDelta(ToolCallArgsDeltaEvent {
            call_id: "c-cap".into(),
            delta: big_tool.clone(),
        }),
    });
    model.apply(&Event {
        id: EVENT_ID_NONE.into(),
        seq: 5,
        msg: EventMsg::ToolCallOutputDelta(ToolCallOutputDeltaEvent {
            call_id: "c-cap".into(),
            delta: big_tool,
            is_stderr: false,
        }),
    });
    match &model.items[1] {
        ChatItem::ToolCall { args, output, .. } => {
            assert!(args.ends_with(STREAM_TRUNCATED_SUFFIX));
            assert!(args.len() <= MAX_TOOL_STREAM_BYTES);
            assert!(output.ends_with(STREAM_TRUNCATED_SUFFIX));
            assert!(output.len() <= MAX_TOOL_STREAM_BYTES);
        }
        other => panic!("expected tool call, got {other:?}"),
    }
}

#[test]
fn finish_snapshot_keeps_deltas_for_new_tools_and_drops_stale_lag() {
    use zhuye_protocol::{ToolCallArgsDeltaEvent, ToolCallBeginEvent, ToolCallOutputDeltaEvent};

    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    sync.begin_snapshot();
    // 缓冲期内出现 lag 提示、旧工具 c-old 的增量，以及新启动工具 c-new 的 begin/args/output 增量。
    sync.on_event(
        &mut model,
        Event {
            id: EVENT_ID_NONE.into(),
            seq: 1,
            msg: EventMsg::Error(ErrorEvent {
                code: "stream_lagged".into(),
                message: "lagged".into(),
                details: None,
            }),
        },
    );
    sync.on_event(
        &mut model,
        Event {
            id: EVENT_ID_NONE.into(),
            seq: 2,
            msg: EventMsg::ToolCallOutputDelta(ToolCallOutputDeltaEvent {
                call_id: "c-old".into(),
                delta: "stale".into(),
                is_stderr: false,
            }),
        },
    );
    sync.on_event(
        &mut model,
        Event {
            id: EVENT_ID_NONE.into(),
            seq: 3,
            msg: EventMsg::ToolCallBegin(ToolCallBeginEvent {
                call_id: "c-new".into(),
                tool_name: "read".into(),
                args: serde_json::Value::Null,
                child_id: None,
            }),
        },
    );
    sync.on_event(
        &mut model,
        Event {
            id: EVENT_ID_NONE.into(),
            seq: 4,
            msg: EventMsg::ToolCallArgsDelta(ToolCallArgsDeltaEvent {
                call_id: "c-new".into(),
                delta: "{\"path\":\"a.rs\"}".into(),
            }),
        },
    );
    sync.on_event(
        &mut model,
        Event {
            id: EVENT_ID_NONE.into(),
            seq: 5,
            msg: EventMsg::ToolCallOutputDelta(ToolCallOutputDeltaEvent {
                call_id: "c-new".into(),
                delta: "ok".into(),
                is_stderr: false,
            }),
        },
    );

    let snap = SessionSnapshot {
        session_id: "s-tools".into(),
        running: true,
        in_flight_preview: Some(serde_json::json!({
            "user_text": "hi",
            "thinking_text": "",
            "assistant_text": "working",
            "tool_calls": [{"call_id": "c-old", "tool_name": "bash", "done": false, "is_error": false}]
        })),
        ..Default::default()
    };
    sync.finish_snapshot(&mut model, &snap);

    // 过期 lag 提示不应被重放。
    assert!(
        !model
            .items
            .iter()
            .any(|item| matches!(item, ChatItem::Notice { text } if text.contains("重新同步")))
    );
    // 快照中已存在的 c-old 不重复应用旧增量。
    let old_tool = model
        .items
        .iter()
        .find_map(|item| match item {
            ChatItem::ToolCall {
                call_id, output, ..
            } if call_id == "c-old" => Some(output.as_str()),
            _ => None,
        })
        .unwrap();
    assert_eq!(old_tool, "");
    // 新启动工具 c-new 的参数和输出增量完整保留。
    let (new_args, new_out) = model
        .items
        .iter()
        .find_map(|item| match item {
            ChatItem::ToolCall {
                call_id,
                args,
                output,
                ..
            } if call_id == "c-new" => Some((args.as_str(), output.as_str())),
            _ => None,
        })
        .unwrap();
    assert_eq!(new_args, "{\"path\":\"a.rs\"}");
    assert_eq!(new_out, "ok");
}

#[test]
fn truncated_snapshot_without_anchor_falls_back_to_expected_rank() {
    let mut model = ChatModel::new();
    let mut sync = SnapshotSync::new();
    // 发送前无任何权威消息锚点（anchor_tail 为空）。
    sync.begin_snapshot();
    sync.note_local_input(&mut model, "首条消息", false, "sub-first");

    // 旧快照未包含该消息时应保留乐观气泡。
    sync.finish_snapshot(&mut model, &truncated_snap(vec![]));
    assert_eq!(count_user(&model, "首条消息"), 1);

    // 新快照已包含该消息时按 expected_rank 确认为已落盘，不重复绘制。
    sync.begin_snapshot();
    sync.finish_snapshot(&mut model, &truncated_snap(vec![user_rec("首条消息")]));
    assert_eq!(count_user(&model, "首条消息"), 1);
}
