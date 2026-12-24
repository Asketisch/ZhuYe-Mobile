//! DTO 镜像的线格式测试：夹具逐字取自上游 Sidecar / 桌面宿主的序列化结果，防止漂移。

use super::{
    BootstrapInfo, LiveSessionSummary, SessionSnapshot, SharedWorkspaceEntry, StatusInfo,
    TailscaleTrustMode,
};
use serde_json::json;

#[test]
fn status_info_parses_sidecar_payload() {
    // 上游 server/mod.rs `("GET", "/status")` 的内联 json!。
    let v = json!({
        "status": "ok", "ready": true, "model": "anthropic/claude", "workspace": "/Users/demon/Code",
        "active_agent": "default", "session_id": null, "share_workspaces": true,
        "allow_remote_write": true, "mobile_web_enabled": true, "trust_mode": "same-user-auto",
        "version": "0.1.4", "submodule_version": "0.1.27"
    });
    let s: StatusInfo = serde_json::from_value(v).unwrap();
    assert!(s.ready && s.share_workspaces && s.allow_remote_write && s.mobile_web_enabled);
    assert_eq!(s.trust_mode, TailscaleTrustMode::SameUserAuto);
    assert_eq!(s.version, "0.1.4");
    assert!(!s.trust_mode.requires_token());
}

#[test]
fn status_info_tolerates_older_sidecar_without_mobile_field() {
    let s: StatusInfo =
        serde_json::from_value(json!({"status": "ok", "trust_mode": "token-only"})).unwrap();
    assert!(!s.mobile_web_enabled);
    assert!(s.trust_mode.requires_token());
    assert_eq!(s.trust_mode.as_str(), "token-only");
}

#[test]
fn unknown_trust_mode_falls_back_to_strictest() {
    let s: StatusInfo = serde_json::from_value(json!({"trust_mode": "future-mode"})).unwrap();
    assert_eq!(s.trust_mode, TailscaleTrustMode::Unknown);
    assert!(s.trust_mode.requires_token());
}

#[test]
fn bootstrap_parses_mobile_api_payload() {
    let v = json!({
        "host_name": "demon-mac", "dns_name": "demon-mac.tail1234.ts.net.", "tailnet_name": "tail1234.ts.net",
        "ipv4": ["100.107.6.115"], "port": 4732, "version": "0.1.4", "submodule_version": "0.1.27",
        "share_workspaces": true, "allow_remote_write": true, "trust_mode": "same-user-plus-token",
        "auth_required": true, "desktop": {"status": "ok", "ready": true, "model": "gpt", "workspace": "/w",
            "active_agent": "default", "session_id": null, "share_workspaces": true,
            "allow_remote_write": true, "trust_mode": "same-user-plus-token",
            "version": "0.1.4", "submodule_version": "0.1.27"}
    });
    let b: BootstrapInfo = serde_json::from_value(v).unwrap();
    assert_eq!(b.host_name, "demon-mac");
    assert_eq!(b.ipv4, vec!["100.107.6.115".to_string()]);
    assert!(b.auth_required);
    assert_eq!(b.desktop["model"], "gpt");
}

#[test]
fn live_session_summary_is_camel_case() {
    let v = json!([{
        "sessionId": "11111111-2222-4333-8444-555555555555", "title": "重构 auth", "workspace": "/w",
        "model": "gpt", "slot": "foreground", "running": true, "pendingCount": 2,
        "permissionMode": "prompt", "readonly": false
    }]);
    let list: Vec<LiveSessionSummary> = serde_json::from_value(v).unwrap();
    assert_eq!(list[0].session_id, "11111111-2222-4333-8444-555555555555");
    assert_eq!(list[0].pending_count, 2);
    assert!(!list[0].readonly);
}

#[test]
fn shared_workspace_entry_keeps_snake_case_names() {
    let v = json!([{"path": "/w", "label": "w", "last_used": 1700000000, "session_count": 3, "is_current": true}]);
    let list: Vec<SharedWorkspaceEntry> = serde_json::from_value(v).unwrap();
    assert!(list[0].is_current);
    assert_eq!(list[0].session_count, 3);
}

#[test]
fn snapshot_parses_live_sessions_payload_with_in_flight_preview() {
    let v = json!({
        "session_id": "11111111-2222-4333-8444-555555555555", "title": "t", "slot": "background",
        "workspace": "/w", "model": "gpt", "running": true, "permission_mode": "auto",
        "records": [
            {"type": "session_meta", "session_id": "11111111-2222-4333-8444-555555555555", "model": "gpt",
             "started_at": "2026-12-22T00:00:00Z"},
            {"type": "message", "turn_id": "11111111-2222-4333-8444-555555555555", "role": "assistant",
             "content": [{"type": "text", "text": "hi"}]},
            {"type": "tool_execution", "session_id": "11111111-2222-4333-8444-555555555555",
             "turn_id": "11111111-2222-4333-8444-555555555555", "call_id": "c1", "tool_name": "bash",
             "phase": "completed", "is_error": false, "at": "2026-12-22T00:00:01Z"}
        ],
        "records_truncated": false,
        "pending_interactions": [],
        "in_flight_preview": {"user_text": "继续", "thinking_text": "…", "assistant_text": "好的",
            "tool_calls": [{"call_id": "c2", "tool_name": "read", "done": false, "is_error": false}]}
    });
    let s: SessionSnapshot = serde_json::from_value(v).unwrap();
    assert_eq!(s.records.len(), 3);
    assert!(!s.records_truncated);
    let preview = s.in_flight().expect("preview parses");
    assert_eq!(preview.assistant_text, "好的");
    assert_eq!(preview.tool_calls[0].tool_name, "read");
}

#[test]
fn snapshot_without_preview_is_none() {
    let s: SessionSnapshot =
        serde_json::from_value(json!({"session_id": "x", "records": []})).unwrap();
    assert!(s.in_flight().is_none());
    assert!(!s.records_truncated);
}

#[test]
fn snapshot_parses_records_truncated_flag() {
    let s: SessionSnapshot = serde_json::from_value(json!({
        "session_id": "x",
        "records": [],
        "records_truncated": true
    }))
    .unwrap();
    assert!(s.records_truncated);
}

#[test]
fn status_and_bootstrap_default_permissions_to_false() {
    let s: StatusInfo = serde_json::from_value(json!({"status": "ok"})).unwrap();
    assert!(!s.share_workspaces && !s.allow_remote_write);
    let b: BootstrapInfo = serde_json::from_value(json!({"host_name": "mac"})).unwrap();
    assert!(!b.share_workspaces && !b.allow_remote_write);
}
