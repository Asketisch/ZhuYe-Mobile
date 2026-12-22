//! 模拟 Sidecar 的会话 WebSocket：握手、挂起交互与脚本化回合。
//!
//! 前台会话自带三类挂起交互（工具审批、选择题、自由输入）；`user_input` / `steer`
//! 触发一段脚本化回合（思考 → 工具调用 → 流式回复 → 完成），其余操作回对应的事件。

use std::collections::HashMap;
use std::future::Future;

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use zhuye_protocol::{
    EVENT_ID_NONE, Event, EventMsg, PluginsConfiguredEvent, SessionConfiguredEvent, ThreadId,
};

use crate::data::{FG, TURN_ID, pending_interactions};
use crate::util::Ws;

pub(crate) async fn session_ws(ws: Ws, query: HashMap<String, String>) {
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        while let Some(text) = rx.recv().await {
            if sink.send(Message::Text(text.into())).await.is_err() {
                return;
            }
        }
        let _ = sink.send(Message::Close(None)).await;
    });
    // 握手两帧与上游一致：plugins 事件 + `SessionConfigured`。用协议类型序列化，保证字段齐全；
    // 新建会话（没带 session_id）时由这里分配 id，与桌面端的行为相同。
    let session_id = query
        .get("session_id")
        .cloned()
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let mut configured = SessionConfiguredEvent::new("gpt-5", "mock");
    configured.session_id =
        ThreadId(uuid::Uuid::parse_str(&session_id).unwrap_or_else(|_| uuid::Uuid::new_v4()));
    for (seq, msg) in [
        (
            0,
            EventMsg::PluginsConfigured(PluginsConfiguredEvent::default()),
        ),
        (1, EventMsg::SessionConfigured(configured)),
    ] {
        let frame = Event {
            id: EVENT_ID_NONE.into(),
            seq,
            msg,
        };
        let _ = tx.send(serde_json::to_string(&frame).unwrap_or_default());
    }
    if session_id == FG {
        let _ = tx.send(event(2, json!({"type": "pending_interactions", "session_id": FG, "interactions": pending_interactions()})));
    }
    let mut seq = 3u64;
    while let Some(Ok(msg)) = stream.next().await {
        let Message::Text(text) = msg else {
            continue;
        };
        let Ok(sub) = serde_json::from_str::<Value>(text.as_str()) else {
            continue;
        };
        let op = &sub["op"];
        let Some(kind) = op["type"].as_str() else {
            continue;
        };
        let id = op["id"].as_str().unwrap_or_default().to_owned();
        // 提交日志：端到端验证时据此确认移动端发出的回执内容。
        eprintln!("WS <- {}", compact(op));
        let mut send = |msg: Value| {
            seq += 1;
            let _ = tx.send(event(seq, msg));
        };
        match kind {
            "user_input" | "steer" => {
                let tx = tx.clone();
                tokio::spawn(scripted_turn(tx));
            }
            "interrupt" => send(
                json!({"type": "turn_aborted", "turn_id": TURN_ID, "reason": "user_interrupt"}),
            ),
            "compact" => send(
                json!({"type": "context_compacted", "strategy": "llm_summarize", "removed_messages": 12, "before_tokens": 9000, "after_tokens": 3200}),
            ),
            "rename_session" => send(
                json!({"type": "session_title_updated", "session_id": query.get("session_id").cloned().unwrap_or_default(), "title": op["title"], "source": "user"}),
            ),
            "set_permission_mode" => {
                send(json!({"type": "permission_mode_changed", "from": "prompt", "to": op["mode"]}))
            }
            "tool_approval" => send(
                json!({"type": "interaction_resolved", "request_id": id, "kind": {"type": "tool", "tool_name": "write_file"}, "outcome": "answered"}),
            ),
            "hook_approval" => send(
                json!({"type": "interaction_resolved", "request_id": id, "kind": {"type": "hook", "hook_name": "PreToolUse"}, "outcome": "answered"}),
            ),
            "plan_approval" => send(
                json!({"type": "interaction_resolved", "request_id": id, "kind": {"type": "plan", "plan_id": id}, "outcome": "answered"}),
            ),
            "ask_user_question_response" => send(
                json!({"type": "interaction_resolved", "request_id": id, "kind": {"type": "question"}, "outcome": "answered"}),
            ),
            "ask_user_input_response" => send(
                json!({"type": "interaction_resolved", "request_id": id, "kind": {"type": "ask_user"}, "outcome": "answered"}),
            ),
            "mcp_elicitation_response" => send(
                json!({"type": "interaction_resolved", "request_id": id, "kind": {"type": "tool", "tool_name": "mcp"}, "outcome": "answered"}),
            ),
            _ => {}
        }
    }
    drop(tx);
    let _ = writer.await;
}

/// 提交内容压成一行，过长时截断。
fn compact(op: &Value) -> String {
    let text = op.to_string();
    match text.char_indices().nth(240) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text,
    }
}

fn event(seq: u64, msg: Value) -> String {
    json!({"id": "33333333-3333-4333-8444-555555555555", "seq": seq, "msg": msg}).to_string()
}

/// 脚本化回合：思考 → 工具调用（含参数与输出增量）→ 流式回复 → 完成。
fn scripted_turn(tx: mpsc::UnboundedSender<String>) -> impl Future<Output = ()> {
    let steps: Vec<(u64, Value)> = vec![
        (
            80,
            json!({"type": "turn_started", "turn_id": TURN_ID, "user_message_id": null}),
        ),
        (
            200,
            json!({"type": "thinking_delta", "delta": "先看一下目录结构，", "kind": "raw"}),
        ),
        (
            160,
            json!({"type": "thinking_delta", "delta": "再决定改哪几个文件。", "kind": "raw"}),
        ),
        (
            240,
            json!({"type": "tool_call_begin", "call_id": "call-9", "tool_name": "bash", "args": {"command": "ls"}, "child_id": null}),
        ),
        (
            120,
            json!({"type": "tool_call_args_delta", "call_id": "call-9", "delta": " -la"}),
        ),
        (
            300,
            json!({"type": "tool_call_output_delta", "call_id": "call-9", "delta": "README.md\n", "is_stderr": false}),
        ),
        (
            300,
            json!({"type": "tool_call_output_delta", "call_id": "call-9", "delta": "src\n", "is_stderr": false}),
        ),
        (
            420,
            json!({"type": "tool_call_end", "call_id": "call-9", "is_error": false, "elapsed_ms": 1180, "child_id": null,
                     "output": {"content": [{"type": "text", "text": "README.md\nsrc\n"}], "is_error": false, "metadata": {}, "elapsed_ms": 1180}}),
        ),
        (
            140,
            json!({"type": "agent_message_delta", "delta": "好的，"}),
        ),
        (
            140,
            json!({"type": "agent_message_delta", "delta": "我看了一下目录。"}),
        ),
        (
            140,
            json!({"type": "agent_message_delta", "delta": "\n\n建议：\n\n1. 把 **鉴权** 抽成中间件\n2. `auth.rs` 只保留令牌刷新\n"}),
        ),
        (
            140,
            json!({"type": "agent_message_delta", "delta": "\n```rust\nfn verify(token: &str) -> Result<Claims, Error> {\n    decode(token).map_err(Error::from)\n}\n```"}),
        ),
        (
            300,
            json!({"type": "turn_complete", "turn_id": TURN_ID, "status": "success",
                     "usage": {"input_tokens": 812, "output_tokens": 156, "cached_tokens": 0, "cache_write_tokens": 0, "total_tokens": 968}}),
        ),
    ];
    async move {
        let mut seq = 100u64;
        for (delay, msg) in steps {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            seq += 1;
            if tx.send(event(seq, msg)).is_err() {
                return;
            }
        }
    }
}
