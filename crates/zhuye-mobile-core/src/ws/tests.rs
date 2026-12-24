//! WebSocket 与 HTTP 的契约测试：在本机起模拟 Sidecar，按上游 `server/ws_bridge.rs` 的行为应答。
//!
//! 夹具中的事件序列取自上游 `server/ws_tests.rs`。

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use zhuye_protocol::{
    CustomEvent, EVENT_ID_NONE, Event, EventMsg, PluginsConfiguredEvent, SessionConfiguredEvent,
    Submission,
};

use super::pty::{PtyEvent, PtyStream};
use super::session::{SessionStream, SessionTarget, StreamEvent};
use crate::error::MobileError;
use crate::http::PeerClient;
use crate::ops;
use crate::protocol::StatusInfo;
use crate::runtime::RuntimeHandle;

const WAIT: Duration = Duration::from_secs(6);

fn plugins_event() -> Event {
    Event {
        id: EVENT_ID_NONE.into(),
        seq: 0,
        msg: EventMsg::PluginsConfigured(PluginsConfiguredEvent::default()),
    }
}

fn configured_event() -> Event {
    Event {
        id: EVENT_ID_NONE.into(),
        seq: 1,
        msg: EventMsg::SessionConfigured(SessionConfiguredEvent::new("stub/m", "stub")),
    }
}

/// 起一个接受 `connections` 次 WebSocket 连接的模拟服务端，返回 `http://127.0.0.1:port`。
async fn ws_server<F, Fut>(connections: usize, handler: F) -> String
where
    F: FnMut(WebSocketStream<TcpStream>, usize) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let mut handler = handler;
        for idx in 0..connections {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let Ok(ws) = tokio_tungstenite::accept_async(stream).await else {
                break;
            };
            tokio::spawn(handler(ws, idx));
        }
    });
    base
}

async fn send_json(ws: &mut WebSocketStream<TcpStream>, ev: &Event) {
    ws.send(Message::Text(serde_json::to_string(ev).unwrap().into()))
        .await
        .unwrap();
}

/// 与上游一致：先推 plugins 事件与 `SessionConfigured`，再把收到的提交 id 以 `Custom` 事件回显。
async fn session_ok(mut ws: WebSocketStream<TcpStream>) {
    send_json(&mut ws, &plugins_event()).await;
    send_json(&mut ws, &configured_event()).await;
    while let Some(Ok(msg)) = ws.next().await {
        if let Message::Text(txt) = msg {
            let sub: Submission = serde_json::from_str(txt.as_str()).unwrap();
            let echo = Event {
                id: EVENT_ID_NONE.into(),
                seq: 2,
                msg: EventMsg::Custom(CustomEvent {
                    kind: "mob.echo".into(),
                    payload: serde_json::json!({ "id": sub.id, "op": sub.op.discriminant() }),
                }),
            };
            send_json(&mut ws, &echo).await;
        } else if matches!(msg, Message::Close(_)) {
            break;
        }
    }
}

/// 握手后立即由服务端关闭连接。
async fn session_handshake_then_close(mut ws: WebSocketStream<TcpStream>) {
    send_json(&mut ws, &plugins_event()).await;
    send_json(&mut ws, &configured_event()).await;
    let _ = ws.close(None).await;
}

async fn session_reject_open(mut ws: WebSocketStream<TcpStream>) {
    ws.send(Message::Text(
        r#"{"error":"workspace query param required (or session_id with live=1)"}"#.into(),
    ))
    .await
    .unwrap();
    let _ = ws.close(None).await;
}

async fn next_event(stream: &mut SessionStream) -> StreamEvent {
    tokio::time::timeout(WAIT, stream.recv())
        .await
        .expect("event within timeout")
        .expect("stream alive")
}

fn client(base: &str) -> Arc<PeerClient> {
    Arc::new(PeerClient::with_endpoint(base, Some("WS-TOK")).unwrap())
}

#[tokio::test]
async fn session_stream_opens_delivers_handshake_and_submits() {
    let (done_tx, done_rx) = oneshot::channel::<()>();
    let done_tx = Arc::new(std::sync::Mutex::new(Some(done_tx)));
    let base = ws_server(1, move |ws, _| {
        let done_tx = done_tx.clone();
        async move {
            session_ok(ws).await;
            if let Some(tx) = done_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
        }
    })
    .await;
    let rt = RuntimeHandle::new().unwrap();
    let mut stream = SessionStream::connect(
        &rt,
        client(&base),
        SessionTarget {
            workspace: Some("/w".into()),
            session_id: None,
            live: false,
        },
    );

    assert!(matches!(next_event(&mut stream).await, StreamEvent::Opened));
    assert!(matches!(
        next_event(&mut stream).await,
        StreamEvent::Event(Event {
            msg: EventMsg::PluginsConfigured(_),
            ..
        })
    ));
    assert!(matches!(
        next_event(&mut stream).await,
        StreamEvent::Event(Event {
            msg: EventMsg::SessionConfigured(_),
            ..
        })
    ));

    let sub = ops::user_input("你好");
    let sub_id = sub.id.clone();
    stream.submit(sub).unwrap();
    match next_event(&mut stream).await {
        StreamEvent::Event(Event {
            msg: EventMsg::Custom(c),
            ..
        }) => {
            assert_eq!(c.kind, "mob.echo");
            assert_eq!(c.payload["id"], sub_id.as_str());
            assert_eq!(c.payload["op"], "user_input");
        }
        other => panic!("unexpected: {other:?}"),
    }
    drop(stream);
    tokio::time::timeout(WAIT, done_rx).await.unwrap().unwrap();
}

#[tokio::test]
async fn session_stream_parts_split_submit_from_receive() {
    let base = ws_server(1, |ws, _| session_ok(ws)).await;
    let rt = RuntimeHandle::new().unwrap();
    let (submitter, mut events) =
        SessionStream::connect(&rt, client(&base), SessionTarget::default()).into_parts();
    let open = tokio::time::timeout(WAIT, events.recv()).await.unwrap();
    assert!(matches!(open, Some(StreamEvent::Opened)));

    // 提交端可克隆，且在接收端被收事件任务独占时仍可发送。
    let cloned = submitter.clone();
    cloned.submit(ops::user_input("hi")).unwrap();
    let echoed = tokio::time::timeout(WAIT, events.recv()).await.unwrap();
    assert!(matches!(
        echoed,
        Some(StreamEvent::Event(Event {
            msg: EventMsg::PluginsConfigured(_),
            ..
        }))
    ));
    // 握手帧之后才是回显。
    let echoed = tokio::time::timeout(WAIT, events.recv()).await.unwrap();
    assert!(matches!(
        echoed,
        Some(StreamEvent::Event(Event {
            msg: EventMsg::SessionConfigured(_),
            ..
        }))
    ));
    let echoed = tokio::time::timeout(WAIT, events.recv()).await.unwrap();
    assert!(matches!(
        echoed,
        Some(StreamEvent::Event(Event {
            msg: EventMsg::Custom(CustomEvent { kind, .. }),
            ..
        })) if kind == "mob.echo"
    ));

    // 两端都丢弃后流任务才会退出：只剩提交端时连接仍然存活。
    drop(events);
    assert!(submitter.submit(ops::user_input("still open")).is_ok());
}

#[tokio::test]
async fn session_stream_reconnects_after_close() {
    let base = ws_server(2, |ws, _| session_handshake_then_close(ws)).await;
    let rt = RuntimeHandle::new().unwrap();
    let mut stream = SessionStream::connect(&rt, client(&base), SessionTarget::default());
    assert!(matches!(next_event(&mut stream).await, StreamEvent::Opened));
    let mut saw_closed = false;
    let mut saw_reopened = false;
    let deadline = tokio::time::Instant::now() + WAIT;
    while tokio::time::Instant::now() < deadline {
        match next_event(&mut stream).await {
            StreamEvent::Closed { .. } => saw_closed = true,
            StreamEvent::Opened if saw_closed => {
                saw_reopened = true;
                break;
            }
            StreamEvent::Failed { .. } => panic!("服务端关闭不应视为拒绝"),
            _ => {}
        }
    }
    assert!(saw_closed, "应先收到断开事件");
    assert!(saw_reopened, "断开后应自动重连");
}

#[tokio::test]
async fn session_stream_stops_on_open_rejection() {
    let (done_tx, done_rx) = oneshot::channel::<()>();
    let done_tx = Arc::new(std::sync::Mutex::new(Some(done_tx)));
    let base = ws_server(1, move |ws, _| {
        let done_tx = done_tx.clone();
        async move {
            session_reject_open(ws).await;
            if let Some(tx) = done_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
        }
    })
    .await;
    let rt = RuntimeHandle::new().unwrap();
    let mut stream = SessionStream::connect(&rt, client(&base), SessionTarget::default());
    assert!(matches!(next_event(&mut stream).await, StreamEvent::Opened));
    match next_event(&mut stream).await {
        StreamEvent::Failed { code, message } => {
            assert_eq!(code, "open_rejected");
            assert!(message.contains("缺少工作区参数"), "{message}");
        }
        other => panic!("unexpected: {other:?}"),
    }
    // 拒绝后不再重连：流任务退出，`recv` 返回 `None`。
    assert!(stream.recv().await.is_none());
    tokio::time::timeout(WAIT, done_rx).await.unwrap().unwrap();
}

#[tokio::test]
async fn session_stream_preserves_unknown_future_events() {
    let base = ws_server(1, |mut ws, _| async move {
        send_json(&mut ws, &plugins_event()).await;
        ws.send(Message::Text(
            r#"{"id":"","seq":3,"msg":{"type":"future_quantum_event","alpha":42}}"#.into(),
        ))
        .await
        .unwrap();
        let _ = ws.close(None).await;
    })
    .await;
    let rt = RuntimeHandle::new().unwrap();
    let mut stream = SessionStream::connect(&rt, client(&base), SessionTarget::default());
    let mut unknown = None;
    let deadline = tokio::time::Instant::now() + WAIT;
    while tokio::time::Instant::now() < deadline {
        match next_event(&mut stream).await {
            StreamEvent::Unknown { raw_type, payload } => {
                unknown = Some((raw_type, payload));
                break;
            }
            StreamEvent::Closed { .. } | StreamEvent::Failed { .. } => {
                panic!("不应在未知事件前结束")
            }
            _ => {}
        }
    }
    let (raw_type, payload) = unknown.expect("收到未知事件");
    assert_eq!(raw_type, "future_quantum_event");
    assert_eq!(payload["alpha"], 42);
}

#[tokio::test]
async fn pty_stream_decodes_split_utf8_and_exit() {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD;
    let bytes = "你好\n".as_bytes();
    let (first, second) = bytes.split_at(2); // 「你」(3 字节) 被拆成 2 + 1
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pty_base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        let _ = ws
            .send(Message::Text(
                format!(r#"{{"type":"output","data_b64":"{}"}}"#, b64.encode(first)).into(),
            ))
            .await;
        // 等客户端发来 input 与 resize 后再推第二块与 exit，顺便校验上行帧。
        let (mut got_input, mut got_resize) = (false, false);
        while !(got_input && got_resize) {
            let Some(Ok(Message::Text(txt))) = ws.next().await else {
                panic!("终端流在收到 input / resize 前关闭");
            };
            let v: serde_json::Value = serde_json::from_str(txt.as_str()).unwrap();
            if v["type"] == "input" {
                let raw = b64.decode(v["data_b64"].as_str().unwrap()).unwrap();
                assert_eq!(raw, b"ls\r");
                got_input = true;
            } else if v["type"] == "resize" {
                assert_eq!(
                    (v["cols"].as_u64().unwrap(), v["rows"].as_u64().unwrap()),
                    (100, 30)
                );
                got_resize = true;
            }
        }
        let _ = ws
            .send(Message::Text(
                format!(r#"{{"type":"output","data_b64":"{}"}}"#, b64.encode(second)).into(),
            ))
            .await;
        let _ = ws
            .send(Message::Text(r#"{"type":"exit","code":0}"#.into()))
            .await;
    });

    let rt = RuntimeHandle::new().unwrap();
    let mut pty = PtyStream::connect(&rt, client(&pty_base), "/w", 100, 30);
    // 第一帧只带「你」的前 2 个字节，尚不能解码；先发上行帧，服务端才会补齐剩余字节。
    pty.input(b"ls\r".to_vec()).unwrap();
    pty.resize(100, 30).unwrap();
    assert_eq!(
        tokio::time::timeout(WAIT, pty.recv()).await.unwrap(),
        Some(PtyEvent::Opened)
    );
    // 两帧的字节拼成完整的「你好\n」，作为一条输出事件送达，不产生乱码。
    assert_eq!(
        tokio::time::timeout(WAIT, pty.recv())
            .await
            .unwrap()
            .unwrap(),
        PtyEvent::Output("你好\n".into())
    );
    assert_eq!(
        tokio::time::timeout(WAIT, pty.recv())
            .await
            .unwrap()
            .unwrap(),
        PtyEvent::Exit { code: Some(0) }
    );
    assert_eq!(
        tokio::time::timeout(WAIT, pty.recv())
            .await
            .unwrap()
            .unwrap(),
        PtyEvent::Closed
    );
    assert!(pty.recv().await.is_none());
}

#[tokio::test]
async fn http_errors_follow_sidecar_status_codes() {
    // 裸 TCP 模拟 Sidecar：第一次 401，第二次返回空的 `/status` 负载。
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let unauthorized = "{\"error\":\"missing or invalid bearer token\"}";
        let bodies = [
            format!(
                "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{unauthorized}",
                unauthorized.len()
            ),
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_string(),
        ];
        for body in &bodies {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf).await;
            let _ = stream.write_all(body.as_bytes()).await;
        }
    });
    let client = PeerClient::with_endpoint(&base, None).unwrap();
    let err = client.status().await.unwrap_err();
    assert!(matches!(err, MobileError::Http { status: 401, .. }));
    assert!(err.to_string().contains("访问口令"), "{err}");
    let ok = client.status().await.unwrap();
    // 空对象按 serde 字段默认值补齐（权限字段 fail-closed：`share_workspaces` / `allow_remote_write` 为 false）。
    let expected: StatusInfo = serde_json::from_str("{}").unwrap();
    assert_eq!(ok, expected);
    assert!(ok.ready && !ok.share_workspaces && !ok.allow_remote_write);
}

#[tokio::test]
async fn queued_submission_during_backoff_flushes_after_reconnect() {
    let (got_tx, got_rx) = oneshot::channel::<String>();
    let got_tx = Arc::new(tokio::sync::Mutex::new(Some(got_tx)));
    let base = ws_server(2, move |mut ws, idx| {
        let got_tx = got_tx.clone();
        async move {
            let _ = ws
                .send(Message::Text(
                    serde_json::to_string(&plugins_event()).unwrap().into(),
                ))
                .await;
            let _ = ws
                .send(Message::Text(
                    serde_json::to_string(&configured_event()).unwrap().into(),
                ))
                .await;
            if idx == 0 {
                let _ = ws.close(None).await;
                return;
            }
            if let Some(Ok(Message::Text(txt))) = ws.next().await
                && let Some(tx) = got_tx.lock().await.take()
            {
                let _ = tx.send(txt.to_string());
            }
        }
    })
    .await;
    let rt = RuntimeHandle::new().unwrap();
    let mut s = SessionStream::connect(&rt, client(&base), SessionTarget::default());
    // 等首次打开与断开。
    while let Some(ev) = tokio::time::timeout(WAIT, s.recv()).await.unwrap() {
        if matches!(ev, StreamEvent::Closed { .. }) {
            break;
        }
    }
    s.submit(ops::user_input("断线消息")).unwrap();
    let raw = tokio::time::timeout(WAIT, got_rx).await.unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(v["op"]["type"], "user_input");
    assert_eq!(v["op"]["items"][0]["text"], "断线消息");
}

#[tokio::test]
async fn ws_handshake_401_fails_without_retrying() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf).await;
        let body = r#"{"error":"missing or invalid bearer token"}"#;
        let resp = format!(
            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    });
    let rt = RuntimeHandle::new().unwrap();
    let mut s = SessionStream::connect(&rt, client(&base), SessionTarget::default());
    let ev = tokio::time::timeout(WAIT, s.recv()).await.unwrap().unwrap();
    assert!(
        matches!(ev, StreamEvent::Failed { code, message } if code == "http_401" && message.contains("访问口令"))
    );
    assert!(
        tokio::time::timeout(WAIT, s.recv())
            .await
            .unwrap()
            .is_none()
    );
}
