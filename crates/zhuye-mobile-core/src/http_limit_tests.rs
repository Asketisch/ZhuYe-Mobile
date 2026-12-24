//! `http_limit` 流式上限与错误体截断测试。

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::{MAX_DIFF_BYTES, MAX_ERROR_BYTES, read_error_text, read_text_limited};
use crate::error::MobileError;

async fn spawn_raw_server(response: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/test", listener.local_addr().unwrap());
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf).await;
            let _ = stream.write_all(&response).await;
            let _ = stream.shutdown().await;
        }
    });
    url
}

#[tokio::test]
async fn rejects_oversized_content_length_before_reading_body() {
    let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nhello".to_vec();
    let url = spawn_raw_server(raw).await;
    let resp = reqwest::Client::new().get(url).send().await.unwrap();
    let err = read_text_limited(resp, 32).await.unwrap_err();
    assert!(matches!(
        err,
        MobileError::ResponseTooLarge { limit_bytes: 32 }
    ));
    assert!(err.to_string().contains("返回内容过大"), "{err}");
}

#[tokio::test]
async fn allows_body_exactly_at_limit() {
    let body = "a".repeat(16);
    let raw = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes();
    let url = spawn_raw_server(raw).await;
    let resp = reqwest::Client::new().get(url).send().await.unwrap();
    assert_eq!(read_text_limited(resp, 16).await.unwrap(), body);
}

#[tokio::test]
async fn rejects_chunked_body_exceeding_limit() {
    let chunk = "x".repeat(20);
    let raw = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{chunk}\r\n{:x}\r\n{chunk}\r\n0\r\n\r\n",
        chunk.len(),
        chunk.len()
    )
    .into_bytes();
    let url = spawn_raw_server(raw).await;
    let resp = reqwest::Client::new().get(url).send().await.unwrap();
    let err = read_text_limited(resp, 32).await.unwrap_err();
    assert!(matches!(
        err,
        MobileError::ResponseTooLarge { limit_bytes: 32 }
    ));
}

#[tokio::test]
async fn truncates_oversized_error_body() {
    let body = "e".repeat(200);
    let raw = format!(
        "HTTP/1.1 500 Internal Server Error\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes();
    let url = spawn_raw_server(raw).await;
    let resp = reqwest::Client::new().get(url).send().await.unwrap();
    let text = read_error_text(resp, 64).await;
    assert_eq!(text.len(), 64);
    const {
        assert!(MAX_ERROR_BYTES < MAX_DIFF_BYTES);
        assert!(MAX_DIFF_BYTES > 4 * 1024 * 1024 + 1024);
    }
}

#[tokio::test]
async fn diff_limit_accepts_truncated_upstream_payload_with_json_overhead() {
    let raw_diff = format!(
        "{}\n... [diff truncated at 4194304 bytes]\n",
        "a".repeat(4 * 1024 * 1024)
    );
    let body = serde_json::to_string(&raw_diff).unwrap();
    assert!(body.len() > 4 * 1024 * 1024);
    assert!(body.len() <= MAX_DIFF_BYTES);
}
