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
