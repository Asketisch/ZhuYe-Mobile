//! WebSocket 有界队列与 `PtyEvent::Opened` 契约测试（自 `tests.rs` 拆分以守住 500 行上限）。

use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use zhuye_protocol::{
    EVENT_ID_NONE, Event, EventMsg, PluginsConfiguredEvent, SessionConfiguredEvent,
};

use super::pty::{PtyEvent, PtyStream};
use super::session::{SessionStream, SessionTarget, StreamEvent};
use crate::http::PeerClient;
use crate::ops;
use crate::runtime::RuntimeHandle;

const WAIT: Duration = Duration::from_secs(6);

fn client(base: &str) -> Arc<PeerClient> {
    Arc::new(PeerClient::with_endpoint(base, Some("WS-TOK")).unwrap())
}

#[tokio::test]
async fn pty_emits_opened_before_any_output() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        // 故意保持静默不发任何 output，验证客户端握手成功即收到 Opened。
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = ws.close(None).await;
    });
    let rt = RuntimeHandle::new().unwrap();
    let mut pty = PtyStream::connect(&rt, client(&base), "/w", 80, 24);
    assert_eq!(
        tokio::time::timeout(WAIT, pty.recv()).await.unwrap(),
        Some(PtyEvent::Opened)
    );
    assert_eq!(
        tokio::time::timeout(WAIT, pty.recv()).await.unwrap(),
        Some(PtyEvent::Closed)
    );
}

#[tokio::test]
async fn session_stream_reconnects_when_event_channel_saturates() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let accepted = Arc::new(tokio::sync::Notify::new());
    let accepted_srv = accepted.clone();
    tokio::spawn(async move {
        for idx in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let plugins = Event {
                id: EVENT_ID_NONE.into(),
                seq: 0,
                msg: EventMsg::PluginsConfigured(PluginsConfiguredEvent::default()),
            };
            let configured = Event {
                id: EVENT_ID_NONE.into(),
                seq: 1,
                msg: EventMsg::SessionConfigured(SessionConfiguredEvent::new("stub/m", "stub")),
            };
            let _ = ws
                .send(Message::Text(
                    serde_json::to_string(&plugins).unwrap().into(),
                ))
                .await;
            let _ = ws
                .send(Message::Text(
                    serde_json::to_string(&configured).unwrap().into(),
                ))
                .await;
            if idx == 0 {
                // 持续灌入超过 EVENT_CHANNEL_CAP(512) 的帧，模拟界面卡顿导致队列饱和。
                for seq in 2..700u64 {
                    let ev = Event {
                        id: EVENT_ID_NONE.into(),
                        seq,
                        msg: EventMsg::Custom(zhuye_protocol::CustomEvent {
                            kind: "flood".into(),
                            payload: serde_json::json!({ "seq": seq }),
                        }),
                    };
                    if ws
                        .send(Message::Text(serde_json::to_string(&ev).unwrap().into()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                let _ = ws.close(None).await;
            } else {
                accepted_srv.notify_one();
                let _ = ws.next().await;
            }
        }
    });

    let rt = RuntimeHandle::new().unwrap();
    let mut stream = SessionStream::connect(&rt, client(&base), SessionTarget::default());
    // 故意暂停消费，让流任务触发满队列断开并自动重连到第 2 条连接。
    tokio::time::timeout(WAIT, accepted.notified())
        .await
        .unwrap();
    assert!(stream.submit(ops::user_input("after")).is_ok());
    let mut saw_event = false;
    while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(200), stream.recv()).await {
        if matches!(ev, StreamEvent::Event(_)) {
            saw_event = true;
            break;
        }
    }
    assert!(saw_event);
}

#[tokio::test]
async fn pty_rejects_oversized_ws_message() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        let oversized = "x".repeat(super::util::PTY_WS_MAX_MESSAGE_BYTES + 1024);
        let _ = ws.send(Message::Text(oversized.into())).await;
    });
    let rt = RuntimeHandle::new().unwrap();
    let mut pty = PtyStream::connect(&rt, client(&base), "/w", 80, 24);
    assert_eq!(
        tokio::time::timeout(WAIT, pty.recv()).await.unwrap(),
        Some(PtyEvent::Opened)
    );
    let err = tokio::time::timeout(WAIT, pty.recv()).await.unwrap();
    assert!(matches!(err, Some(PtyEvent::Error(_))), "got {err:?}");
    assert_eq!(
        tokio::time::timeout(WAIT, pty.recv()).await.unwrap(),
        Some(PtyEvent::Closed)
    );
}

#[tokio::test]
async fn session_stream_closes_and_reconnects_on_oversized_ws_message() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        let oversized = "y".repeat(super::util::SESSION_WS_MAX_MESSAGE_BYTES + 1024);
        let _ = ws.send(Message::Text(oversized.into())).await;
    });
    let rt = RuntimeHandle::new().unwrap();
    let mut stream = SessionStream::connect(&rt, client(&base), SessionTarget::default());
    assert!(matches!(
        tokio::time::timeout(WAIT, stream.recv()).await.unwrap(),
        Some(StreamEvent::Opened)
    ));
    let next = tokio::time::timeout(WAIT, stream.recv()).await.unwrap();
    assert!(
        matches!(next, Some(StreamEvent::Closed { .. })),
        "got {next:?}"
    );
}

#[tokio::test]
async fn pty_wakes_and_drains_backlog_when_server_goes_silent() {
    use base64::Engine as _;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let done = Arc::new(tokio::sync::Notify::new());
    let done_srv = done.clone();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        // 发送超过 EVENT_CHANNEL_CAP(256) 的输出帧，使尾部进入任务内 backlog，然后保持静默。
        for i in 0..260u32 {
            let payload = if i == 259 {
                "BACKLOG_TAIL".to_string()
            } else {
                format!("L{i}\n")
            };
            let b64 = base64::engine::general_purpose::STANDARD.encode(payload.as_bytes());
            let frame = serde_json::json!({"type": "output", "data_b64": b64}).to_string();
            if ws.send(Message::Text(frame.into())).await.is_err() {
                break;
            }
        }
        // 等待客户端验证完成，不发任何新帧也不关闭连接。
        let _ = tokio::time::timeout(WAIT, done_srv.notified()).await;
        let _ = ws.close(None).await;
    });

    let rt = RuntimeHandle::new().unwrap();
    let mut pty = PtyStream::connect(&rt, client(&base), "/w", 80, 24);
    // 给任务时间把通道灌满并把尾部压入 backlog 进入 select! 等待。
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut received = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), pty.recv()).await {
            Ok(Some(PtyEvent::Output(text))) => {
                received.push_str(&text);
                if received.contains("BACKLOG_TAIL") {
                    break;
                }
            }
            Ok(Some(PtyEvent::Opened)) => {}
            Ok(other) => panic!("意外的终端事件：{other:?}"),
            Err(_) => break,
        }
    }
    done.notify_one();
    assert!(
        received.contains("BACKLOG_TAIL"),
        "服务端静默时应由 ev.reserve() 及时排空积压"
    );
}
