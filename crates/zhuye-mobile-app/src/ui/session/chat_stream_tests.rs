//! `chat_stream` 事件流落后重拉节流逻辑的单元测试。

use std::time::{Duration, Instant};

use super::{LAG_RELOAD_COOLDOWN, should_reload_for_lag};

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
