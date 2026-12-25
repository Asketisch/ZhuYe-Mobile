//! `chat_stream` 事件流落后重拉节流逻辑的单元测试。

use std::time::{Duration, Instant};

use super::super::chat_view::InputSubKey;
use super::{LAG_RELOAD_COOLDOWN, should_reload_for_lag, should_reopen_on_refresh};

#[test]
fn lag_reload_respects_capabilities_inflight_and_cooldown() {
    let t0 = Instant::now();
    assert!(should_reload_for_lag(true, true, false, None, t0));
    assert!(!should_reload_for_lag(false, true, false, None, t0));
    assert!(!should_reload_for_lag(true, false, false, None, t0));
    assert!(!should_reload_for_lag(true, true, true, None, t0));
    assert!(!should_reload_for_lag(
        true,
        true,
        false,
        Some(t0),
        t0 + Duration::from_millis(500)
    ));
    assert!(should_reload_for_lag(
        true,
        true,
        false,
        Some(t0),
        t0 + LAG_RELOAD_COOLDOWN
    ));
}

#[test]
fn refresh_reopens_when_status_unknown_even_if_readonly() {
    assert!(should_reopen_on_refresh(false, false, true));
    assert!(should_reopen_on_refresh(false, false, false));
    assert!(should_reopen_on_refresh(true, true, false));
    assert!(!should_reopen_on_refresh(true, true, true));
    assert!(!should_reopen_on_refresh(true, false, false));
}

#[test]
fn input_sub_key_preserves_request_id_with_colons() {
    let keys = [
        InputSubKey::Ask("ns:req".into()),
        InputSubKey::Deny("ns:req:1".into()),
        InputSubKey::QuestionCustom("ns:req".into(), 0),
        InputSubKey::QuestionCustom("ns:req:1".into(), 2),
    ];
    let kept: Vec<&InputSubKey> = keys.iter().filter(|k| k.request_id() != "ns:req").collect();
    assert_eq!(kept.len(), 2);
    assert!(kept.iter().all(|k| k.request_id() == "ns:req:1"));
}
