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
fn ws_url_switches_scheme_and_appends_token() {
    let client = PeerClient::with_endpoint("http://100.1.2.3:4732/", Some("t ok")).unwrap();
    let url = client.ws_url(
        "/v1/ws/session",
        &[
            ("workspace", "/w x".to_string()),
            ("session_id", "s1".to_string()),
            ("live", "1".to_string()),
        ],
    );
    assert_eq!(
        url,
        "ws://100.1.2.3:4732/v1/ws/session?workspace=%2Fw%20x&session_id=s1&live=1&token=t%20ok"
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
