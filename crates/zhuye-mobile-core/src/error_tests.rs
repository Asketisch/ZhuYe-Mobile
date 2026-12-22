//! `MobileError` 归类规则测试（夹具取自上游 `server/auth.rs`、`server/mod.rs` 的拒绝文本）。

use super::{DEFAULT_DAEMON_PORT, MobileError};

#[test]
fn default_port_matches_upstream() {
    assert_eq!(DEFAULT_DAEMON_PORT, 4732);
}

#[test]
fn unauthorized_maps_to_token_hint() {
    let e = MobileError::from_http(401, r#"{"error":"missing or invalid bearer token"}"#);
    assert!(e.to_string().contains("访问口令"), "{e}");
    assert!(e.is_auth_rejected());
}

#[test]
fn outside_tailscale_range_maps_to_vpn_hint() {
    let e = MobileError::from_http(
        403,
        r#"{"error":"source ip 192.168.1.8 is outside tailscale CGNAT/ULA and loopback"}"#,
    );
    assert!(e.to_string().contains("Tailscale"), "{e}");
}

#[test]
fn missing_identity_maps_to_whois_hint() {
    let e = MobileError::from_http(
        403,
        r#"{"error":"tailscale self user_id unavailable for whois verification"}"#,
    );
    assert!(e.to_string().contains("无法确认 Tailscale 身份"), "{e}");
}

#[test]
fn disabled_mobile_web_maps_to_toggle_hint() {
    let e = MobileError::from_http(404, r#"{"error":"mobile web UI is disabled"}"#);
    assert!(e.to_string().contains("移动端 Web 控制端点"), "{e}");
}

#[test]
fn plain_404_mentions_upgrade() {
    let e = MobileError::from_http(404, r#"{"error":"unknown mobile api route"}"#);
    assert!(e.to_string().contains("remote-connect"), "{e}");
}

#[test]
fn non_json_body_is_truncated_into_message() {
    let body = "x".repeat(500);
    let e = MobileError::from_http(500, &body);
    let text = e.to_string();
    assert!(text.starts_with("桌面端内部错误"), "{text}");
    assert!(text.chars().count() < 300, "{text}");
}

#[test]
fn transient_classification() {
    assert!(MobileError::Timeout.is_transient());
    assert!(MobileError::Stream("x".into()).is_transient());
    assert!(!MobileError::InvalidInput("x".into()).is_transient());
}

#[test]
fn maps_additional_upstream_errors_to_chinese() {
    let e = MobileError::from_http(
        403,
        r#"{"error":"remote write operations are disabled by peer"}"#,
    );
    assert!(e.to_string().contains("远程写入"), "{e}");
    let e = MobileError::from_http(403, r#"{"error":"workspace sharing disabled"}"#);
    assert!(e.to_string().contains("工作区共享"), "{e}");
    let e = MobileError::from_http(403, r#"{"error":"remote PTY disabled"}"#);
    assert!(e.to_string().contains("远程终端"), "{e}");
    let e = MobileError::from_http(404, r#"{"error":"workspace not found"}"#);
    assert!(e.to_string().contains("找不到该工作区"), "{e}");
    let e = MobileError::from_http(400, r#"{"error":"invalid session id"}"#);
    assert!(e.to_string().contains("会话 ID 无效"), "{e}");
}
