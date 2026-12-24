//! `add_peer_dialogs` 确认决策单测（M6 局域网/公网分级 + L2 未探测/失败文案区分）。

use zhuye_mobile_core::pairing::EndpointSecurity;

use super::{probe_confirm_copy, save_confirm_copy};

#[test]
fn probe_confirm_gates_only_non_tailnet_plaintext() {
    assert!(probe_confirm_copy(EndpointSecurity::Https, true).is_none());
    assert!(probe_confirm_copy(EndpointSecurity::PlainTailnetOrLoopback, true).is_none());

    let lan = probe_confirm_copy(EndpointSecurity::PlainLan, false).expect("LAN requires confirm");
    assert!(!lan.danger);
    assert!(lan.title.contains("局域网"));

    let lan_reused = probe_confirm_copy(EndpointSecurity::PlainLan, true).expect("LAN reused");
    assert!(lan_reused.message.contains("已保存的访问口令"));

    let pub_ep =
        probe_confirm_copy(EndpointSecurity::PlainPublic, false).expect("public requires confirm");
    assert!(pub_ep.danger);
    assert!(pub_ep.title.contains("公网"));
}

#[test]
fn save_confirm_distinguishes_lan_public_and_probe_status() {
    assert!(save_confirm_copy(EndpointSecurity::Https, Some(Ok(()))).is_none());
    assert!(save_confirm_copy(EndpointSecurity::PlainTailnetOrLoopback, Some(Ok(()))).is_none());

    let never =
        save_confirm_copy(EndpointSecurity::PlainTailnetOrLoopback, None).expect("untested");
    assert!(never.title.contains("尚未测试"));
    assert!(!never.danger);

    let failed = save_confirm_copy(EndpointSecurity::PlainTailnetOrLoopback, Some(Err(())))
        .expect("failed probe");
    assert!(failed.title.contains("上次探测未成功"));
    assert!(!failed.danger);

    let lan_ok = save_confirm_copy(EndpointSecurity::PlainLan, Some(Ok(()))).expect("lan ok");
    assert!(lan_ok.title.contains("局域网"));
    assert!(!lan_ok.danger);

    let lan_fail =
        save_confirm_copy(EndpointSecurity::PlainLan, Some(Err(()))).expect("lan failed");
    assert!(lan_fail.message.contains("上次探测未成功"));

    let pub_ok = save_confirm_copy(EndpointSecurity::PlainPublic, Some(Ok(()))).expect("pub ok");
    assert!(pub_ok.title.contains("公网"));
    assert!(pub_ok.danger);
}
