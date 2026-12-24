//! WS 鉴权请求头（`Authorization: Bearer`）与握手 `403` fail-fast 回归测试。

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use super::{PtyStream, SessionStream, SessionTarget, StreamEvent};
use crate::http::PeerClient;
use crate::runtime::RuntimeHandle;

const WAIT: Duration = Duration::from_secs(3);

async fn capture_ws_request_headers(
    status_line: &'static str,
    body: &'static str,
) -> (String, oneshot::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).await.unwrap();
        let raw = String::from_utf8_lossy(&buf[..n]).into_owned();
        let _ = tx.send(raw);
        let resp = format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    });
    (base, rx)
}

#[tokio::test]
async fn session_ws_uses_bearer_header_and_fails_fast_on_403() {
    let (base, rx) =
        capture_ws_request_headers("403 Forbidden", r#"{"error":"workspace sharing disabled"}"#)
            .await;
    let rt = RuntimeHandle::new().unwrap();
    let client = Arc::new(PeerClient::with_endpoint(&base, Some("TOK-SESS")).unwrap());
    let mut s = SessionStream::connect(&rt, client, SessionTarget::default());
    let ev = tokio::time::timeout(WAIT, s.recv()).await.unwrap().unwrap();
    assert!(
        matches!(ev, StreamEvent::Failed { code, message } if code == "http_403" && message.contains("工作区共享"))
    );
    assert!(
        tokio::time::timeout(WAIT, s.recv())
            .await
            .unwrap()
            .is_none()
    );

    let raw = tokio::time::timeout(WAIT, rx).await.unwrap().unwrap();
    let first_line = raw.lines().next().unwrap_or_default();
    assert!(
        !first_line.contains("token="),
        "token leaked in URL: {first_line}"
    );
    assert!(
        raw.to_ascii_lowercase()
            .contains("authorization: bearer tok-sess"),
        "missing Bearer header: {raw}"
    );
}

#[tokio::test]
async fn pty_ws_uses_bearer_header_instead_of_query_token() {
    let (base, rx) =
        capture_ws_request_headers("403 Forbidden", r#"{"error":"remote PTY disabled"}"#).await;
    let rt = RuntimeHandle::new().unwrap();
    let client = Arc::new(PeerClient::with_endpoint(&base, Some("TOK-PTY")).unwrap());
    let _pty = PtyStream::connect(&rt, client, "/tmp", 80, 24);
    let raw = tokio::time::timeout(WAIT, rx).await.unwrap().unwrap();
    let first_line = raw.lines().next().unwrap_or_default();
    assert!(
        !first_line.contains("token="),
        "token leaked in URL: {first_line}"
    );
    assert!(
        raw.to_ascii_lowercase()
            .contains("authorization: bearer tok-pty"),
        "missing Bearer header: {raw}"
    );
}
