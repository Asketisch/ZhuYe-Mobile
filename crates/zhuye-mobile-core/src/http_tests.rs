//! `PeerClient` 的纯函数部分测试（URL 与编码）；真实往返见 `tests/` 下的模拟服务端契约测试。

use super::{PeerClient, encode_query_val};
use crate::pairing::{PairingDraft, PeerConfig};

#[test]
fn encodes_only_reserved_characters() {
    assert_eq!(encode_query_val("aZ0-_.~"), "aZ0-_.~");
    assert_eq!(encode_query_val("/a b?c=1"), "%2Fa%20b%3Fc%3D1");
    assert_eq!(encode_query_val("中"), "%E4%B8%AD");
}

#[test]
fn ws_url_omits_token_and_ws_request_uses_bearer_header() {
    let client = PeerClient::with_endpoint("http://100.1.2.3:4732/", Some("t-secret")).unwrap();
    let params = [
        ("workspace", "/w x".to_string()),
        ("session_id", "s1".to_string()),
        ("live", "1".to_string()),
    ];
    let url = client.ws_url("/v1/ws/session", &params);
    assert_eq!(
        url,
        "ws://100.1.2.3:4732/v1/ws/session?workspace=%2Fw%20x&session_id=s1&live=1"
    );
    let req = client.ws_request("/v1/ws/session", &params).unwrap();
    assert!(!req.uri().to_string().contains("token="), "{req:?}");
    assert_eq!(
        req.headers()
            .get("Authorization")
            .and_then(|v| v.to_str().ok()),
        Some("Bearer t-secret")
    );
}

#[test]
fn ws_url_supports_tls_base() {
    let peer = PeerConfig::from_draft(
        &PairingDraft {
            base_url: "https://mac.ts.net".into(),
            auth_token: None,
            host_label: "mac".into(),
        },
        None,
    );
    let client = PeerClient::new(&peer).unwrap();
    assert_eq!(
        client.ws_url("/v1/ws/pty", &[("cols", "80".to_string())]),
        "wss://mac.ts.net/v1/ws/pty?cols=80"
    );
    assert!(client.token().is_none());
}

#[test]
fn with_endpoint_rejects_userinfo_query_and_fragment() {
    for bad in [
        "http://user:pass@100.1.2.3:4732",
        "http://100.1.2.3:4732?token=secret",
        "http://100.1.2.3:4732#frag",
        "ftp://100.1.2.3:4732",
    ] {
        let err = PeerClient::with_endpoint(bad, Some("t")).unwrap_err();
        let msg = err.to_string();
        assert!(!msg.contains("secret"), "{msg}");
        assert!(!msg.contains("pass"), "{msg}");
    }
}

#[tokio::test]
async fn client_does_not_follow_redirects() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 1024];
        let _ = stream.read(&mut buf).await;
        let resp = "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes()).await;
    });
    let client = PeerClient::with_endpoint(&base, Some("top-secret")).unwrap();
    let err = client.status().await.unwrap_err();
    assert!(
        matches!(err, crate::error::MobileError::Http { status: 302, .. }),
        "{err:?}"
    );
}
