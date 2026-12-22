//! 新建会话的重连契约：`SessionConfigured` 带回的 id 必须用于后续重连。
//!
//! 桌面端在查询串没有 `session_id` 时会新开一个托管会话。若重连仍不带 id，
//! 手机上已经看到的会话会被丢掉，桌面端再开一个空会话。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use zhuye_protocol::{
    EVENT_ID_NONE, Event, EventMsg, PluginsConfiguredEvent, SessionConfiguredEvent, ThreadId,
};

use super::session::{SessionStream, SessionTarget, StreamEvent};
use crate::http::PeerClient;
use crate::runtime::RuntimeHandle;

const WAIT: Duration = Duration::from_secs(6);
const SID: &str = "11111111-1111-4111-8111-111111111111";

fn handshake(session_id: &str) -> (Event, Event) {
    let plugins = Event {
        id: EVENT_ID_NONE.into(),
        seq: 0,
        msg: EventMsg::PluginsConfigured(PluginsConfiguredEvent::default()),
    };
    let mut configured = SessionConfiguredEvent::new("stub/m", "stub");
    configured.session_id = ThreadId::parse_str(session_id).unwrap();
    let configured = Event {
        id: EVENT_ID_NONE.into(),
        seq: 1,
        msg: EventMsg::SessionConfigured(configured),
    };
    (plugins, configured)
}

#[tokio::test]
async fn new_session_reconnect_reuses_configured_session_id() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_srv = seen.clone();
    tokio::spawn(async move {
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let seen_srv = seen_srv.clone();
            let mut ws = tokio_tungstenite::accept_hdr_async(
                stream,
                move |req: &Request, resp: Response| {
                    seen_srv
                        .lock()
                        .unwrap()
                        .push(req.uri().query().unwrap_or_default().to_owned());
                    Ok(resp)
                },
            )
            .await
            .unwrap();
            let (plugins, configured) = handshake(SID);
            ws.send(Message::Text(
                serde_json::to_string(&plugins).unwrap().into(),
            ))
            .await
            .unwrap();
            ws.send(Message::Text(
                serde_json::to_string(&configured).unwrap().into(),
            ))
            .await
            .unwrap();
            let _ = ws.close(None).await;
            // 读到对端关闭，避免服务端过早丢弃连接。
            let _ = ws.next().await;
        }
    });

    let rt = RuntimeHandle::new().unwrap();
    let client = Arc::new(PeerClient::with_endpoint(&base, None).unwrap());
    let mut stream = SessionStream::connect(
        &rt,
        client,
        SessionTarget {
            workspace: Some("/w".into()),
            session_id: None,
            live: false,
        },
    );

    let mut opened = 0;
    let deadline = tokio::time::Instant::now() + WAIT;
    while opened < 2 && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(WAIT, stream.recv()).await {
            Ok(Some(StreamEvent::Opened)) => opened += 1,
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    assert_eq!(opened, 2, "断开后应自动重连一次");

    let queries = seen.lock().unwrap().clone();
    assert_eq!(queries.len(), 2, "应看到两次握手：{queries:?}");
    assert!(
        !queries[0].contains("session_id="),
        "首次新建会话不应带 session_id：{}",
        queries[0]
    );
    assert!(
        queries[1].contains(&format!("session_id={SID}")),
        "重连必须带上 SessionConfigured 分配的会话 id：{}",
        queries[1]
    );
}
