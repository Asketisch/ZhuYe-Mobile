//! `ChatModel` 错误文案翻译与 `set_text` 字节上限单元测试。

use zhuye_protocol::{
    AgentMessageDelta, EVENT_ID_NONE, ErrorEvent, Event, EventMsg, StreamErrorEvent,
};

use super::{ChatItem, ChatModel, MAX_STREAM_TEXT_BYTES, STREAM_TRUNCATED_SUFFIX};

fn ev(msg: EventMsg) -> Event {
    Event::new(EVENT_ID_NONE, msg)
}

#[test]
fn error_and_stream_error_translate_server_messages() {
    let mut model = ChatModel::new();
    model.apply(&ev(EventMsg::Error(ErrorEvent {
        code: "forbidden".into(),
        message: "remote write operations are disabled".into(),
        details: None,
    })));
    model.apply(&ev(EventMsg::StreamError(StreamErrorEvent {
        code: "NETWORK_ERROR".into(),
        message: "workspace sharing is disabled".into(),
        retry_in_ms: 500,
        ..Default::default()
    })));
    assert_eq!(
        model.items[0],
        ChatItem::Error {
            code: "forbidden".into(),
            message: "桌面端已关闭远程写入权限".into(),
        }
    );
    assert_eq!(
        model.items[1],
        ChatItem::Notice {
            text: "流式重试中：桌面端已关闭工作区共享".into(),
        }
    );
}

#[test]
fn set_text_caps_at_max_stream_text_bytes() {
    let mut model = ChatModel::new();
    model.apply(&ev(EventMsg::AgentMessageDelta(AgentMessageDelta {
        delta: "短文本".into(),
    })));
    let oversized = "你".repeat(MAX_STREAM_TEXT_BYTES / 2);
    model.set_text(0, &oversized);
    let ChatItem::Message { text, .. } = &model.items[0] else {
        panic!("预期为助手消息条目");
    };
    assert!(text.len() <= MAX_STREAM_TEXT_BYTES);
    assert!(text.ends_with(STREAM_TRUNCATED_SUFFIX));
}

#[test]
fn turn_complete_keeps_running_when_has_pending_continuation() {
    let mut model = ChatModel::new();
    model.running = true;
    model.apply(&ev(EventMsg::TurnComplete(
        zhuye_protocol::TurnCompleteEvent {
            turn_id: zhuye_protocol::TurnId::new(),
            usage: Default::default(),
            status: zhuye_protocol::TurnStatus::Success,
            has_pending_continuation: true,
        },
    )));
    assert!(model.running, "有挂起续跑时 running 应保持为 true");

    model.apply(&ev(EventMsg::TurnComplete(
        zhuye_protocol::TurnCompleteEvent {
            turn_id: zhuye_protocol::TurnId::new(),
            usage: Default::default(),
            status: zhuye_protocol::TurnStatus::Success,
            has_pending_continuation: false,
        },
    )));
    assert!(!model.running, "无挂起续跑时 running 应置为 false");
}

#[test]
fn replay_strips_system_reminder_and_reconciles_tool_lifecycle() {
    let snap: crate::protocol::SessionSnapshot = serde_json::from_value(serde_json::json!({
        "session_id": "s-replay",
        "title": null,
        "running": false,
        "records": [
            {
                "type": "message",
                "turn_id": "11111111-2222-4333-8444-555555555555",
                "role": "user",
                "content": "<system-reminder>\n来源数据: tool_output\n</system-reminder>"
            },
            {
                "type": "message",
                "turn_id": "11111111-2222-4333-8444-555555555555",
                "role": "user",
                "content": "[goal continuation] Continue working toward the active goal."
            },
            {
                "type": "message",
                "turn_id": "11111111-2222-4333-8444-555555555555",
                "role": "assistant",
                "content": [
                    {"type": "thinking", "text": "先看文件"},
                    {"type": "tool_use", "id": "call_1", "name": "edit", "args": {"path": "a.rs"}}
                ]
            },
            {
                "type": "tool_execution",
                "session_id": "11111111-2222-4333-8444-555555555555",
                "turn_id": "11111111-2222-4333-8444-555555555555",
                "call_id": "call_1",
                "tool_name": "edit",
                "phase": "started",
                "at": "2026-12-30T00:00:00Z"
            },
            {
                "type": "tool_execution",
                "session_id": "11111111-2222-4333-8444-555555555555",
                "turn_id": "11111111-2222-4333-8444-555555555555",
                "call_id": "call_1",
                "tool_name": "edit",
                "phase": "completed",
                "is_error": false,
                "at": "2026-12-30T00:00:01Z"
            },
            {
                "type": "message",
                "turn_id": "11111111-2222-4333-8444-555555555555",
                "role": "tool",
                "content": [
                    {
                        "type": "tool_result",
                        "call_id": "call_1",
                        "output": {"content": [{"type": "text", "text": "ok"}], "is_error": false, "elapsed_ms": 22}
                    }
                ]
            }
        ],
        "pending_interactions": []
    }))
    .unwrap();

    let mut model = ChatModel::new();
    model.apply_snapshot(&snap);
    assert_eq!(model.items.len(), 3, "got: {:?}", model.items);
    assert!(matches!(&model.items[0], ChatItem::Notice { text } if text.contains("目标")));
    assert!(matches!(&model.items[1], ChatItem::Thinking { text } if text == "先看文件"));
    assert!(matches!(
        &model.items[2],
        ChatItem::ToolCall { call_id, tool_name, args, output, state: super::ToolState::Done, is_error: false, elapsed_ms: Some(22) }
            if call_id == "call_1" && tool_name == "edit" && args.contains("a.rs") && output == "ok"
    ));
}

#[test]
fn turn_complete_and_replay_promoted_disposition_surface_incomplete_notices() {
    let mut model = ChatModel::new();
    for status in [
        zhuye_protocol::TurnStatus::MaxIterations,
        zhuye_protocol::TurnStatus::TokenBudgetExceeded,
        zhuye_protocol::TurnStatus::Stopped,
        zhuye_protocol::TurnStatus::Success,
    ] {
        model.apply(&ev(EventMsg::TurnComplete(
            zhuye_protocol::TurnCompleteEvent {
                turn_id: zhuye_protocol::TurnId::new(),
                usage: Default::default(),
                status,
                has_pending_continuation: false,
            },
        )));
    }
    assert_eq!(model.items.len(), 3, "Success 不应产生未完成提示");
    assert!(matches!(&model.items[0], ChatItem::Notice { text } if text.contains("迭代次数上限")));
    assert!(
        matches!(&model.items[1], ChatItem::Notice { text } if text.contains("Token 预算上限"))
    );
    assert!(matches!(&model.items[2], ChatItem::Notice { text } if text.contains("提前停止")));

    let snap: crate::protocol::SessionSnapshot = serde_json::from_value(serde_json::json!({
        "session_id": "s-incomplete",
        "title": null,
        "running": false,
        "records": [
            {
                "type": "input_disposition",
                "turn_id": "11111111-2222-4333-8444-555555555555",
                "disposition": "promoted",
                "reason": "max_iterations",
                "at": "2026-12-30T00:00:00Z"
            },
            {
                "type": "input_disposition",
                "turn_id": "11111111-2222-4333-8444-555555555556",
                "disposition": "promoted",
                "reason": "token_budget_exceeded",
                "at": "2026-12-30T00:00:01Z"
            },
            {
                "type": "input_disposition",
                "turn_id": "11111111-2222-4333-8444-555555555557",
                "disposition": "promoted",
                "reason": "turn_complete",
                "at": "2026-12-30T00:00:02Z"
            }
        ],
        "pending_interactions": []
    }))
    .unwrap();
    model.apply_snapshot(&snap);
    assert_eq!(model.items.len(), 2, "turn_complete 不应产生未完成提示");
    assert!(matches!(&model.items[0], ChatItem::Notice { text } if text.contains("迭代次数上限")));
    assert!(
        matches!(&model.items[1], ChatItem::Notice { text } if text.contains("Token 预算上限"))
    );
}
