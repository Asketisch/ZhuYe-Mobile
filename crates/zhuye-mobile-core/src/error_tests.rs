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

#[test]
fn maps_loopback_401_and_workspace_scope_403_to_chinese() {
    let e = MobileError::from_http(
        401,
        r#"{"error":"auth_token is required for loopback requests under same-user-auto"}"#,
    );
    assert!(e.to_string().contains("回环地址"), "{e}");
    assert!(e.is_auth_rejected());

    let cases = [
        (
            "workspace is not in shared workspace list on this device",
            "未加入桌面端共享列表",
        ),
        (
            "directory is outside shared workspaces on this device",
            "不在桌面端共享工作区范围内",
        ),
        (
            "session workspace is not shared on this device",
            "所属工作区未共享",
        ),
        (
            "session has no shared workspace binding on this device",
            "未绑定共享工作区",
        ),
        (
            "session does not belong to requested workspace",
            "不属于当前请求的工作区",
        ),
        (
            "proxied loopback request requires auth_token (tailscale whois cannot verify forwarded peer)",
            "经反代转发的回环请求需要配置访问口令",
        ),
        (
            "proxied loopback request cannot verify tailscale whois under same-user-plus-token",
            "无法校验 Tailscale 身份",
        ),
    ];
    for (raw, expected) in cases {
        let body = serde_json::json!({ "error": raw }).to_string();
        let e = MobileError::from_http(403, &body);
        assert!(e.to_string().contains(expected), "{raw} -> {e}");
    }

    let ws_msg =
        super::translate_server_message("workspace is not in shared workspace list on this device");
    assert!(ws_msg.contains("未加入桌面端共享列表"), "{ws_msg}");
}

#[test]
fn maps_503_connection_limit_to_chinese() {
    let e = MobileError::from_http(503, r#"{"error":"too many concurrent connections"}"#);
    assert!(e.to_string().contains("并发连接已满"), "{e}");
    assert!(e.to_string().contains("并发连接数已达上限"), "{e}");
}

#[test]
fn maps_429_and_hosted_pool_errors_to_chinese() {
    let e = MobileError::from_http(
        429,
        r#"{"error":"too many failed auth attempts, retry later"}"#,
    );
    assert!(e.to_string().contains("认证失败次数过多"), "{e}");
    assert!(e.to_string().contains("HTTP 429"), "{e}");
    assert!(
        super::translate_server_message("invalid session_id format: bad!").contains("格式无效")
    );
    assert!(
        super::translate_server_message("too many concurrent hosted sessions (max 32)")
            .contains("32")
    );
}
