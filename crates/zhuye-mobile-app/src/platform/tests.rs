//! 深链解析测试。

use super::parse_deep_link;

#[test]
fn add_link_carries_percent_encoded_pairing_url() {
    let pairing = "http://100.64.0.1:4732/mobile?token=ab%2Fcd&e=1";
    let encoded = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("url", pairing)
        .finish();
    assert_eq!(
        parse_deep_link(&format!("zhuye://add?{encoded}")).as_deref(),
        Some(pairing)
    );
}

#[test]
fn other_schemes_and_hosts_are_ignored() {
    assert_eq!(parse_deep_link("zhuye://open"), None);
    assert_eq!(parse_deep_link("https://example.com/mobile"), None);
    assert_eq!(parse_deep_link("zhuye://add"), None);
    assert_eq!(parse_deep_link("zhuye://add?url="), None);
    assert_eq!(parse_deep_link("zhuye://add?url=%20%20"), None);
    assert_eq!(parse_deep_link("not a url"), None);
}

#[test]
fn seed_routes_map_to_screens() {
    use super::{Seed, seed_route};
    use crate::state::{ChatTarget, Route};
    let seed = Seed {
        peer: Some("http://127.0.0.1:4733".into()),
        open: Some("chat:s-1".into()),
        send: None,
        search: None,
        workspace: "/w".into(),
    };
    assert_eq!(
        seed_route(&seed, "p"),
        Some(Route::Chat {
            peer_id: "p".into(),
            chat: ChatTarget::History {
                workspace: Some("/w".into()),
                session_id: "s-1".into(),
                title: None,
            },
        })
    );
    let files = Seed {
        open: Some("files:/w/src".into()),
        ..seed.clone()
    };
    assert_eq!(
        seed_route(&files, "p"),
        Some(Route::Files {
            peer_id: "p".into(),
            workspace: "/w".into(),
            path: Some("/w/src".into()),
        })
    );
    // 没有设备时任何屏幕都打不开；无法识别的取值被忽略。
    assert_eq!(seed_route(&seed, ""), None);
    let unknown = Seed {
        open: Some("nope".into()),
        ..seed.clone()
    };
    assert_eq!(seed_route(&unknown, "p"), None);
    let empty_chat = Seed {
        open: Some("chat:".into()),
        ..seed.clone()
    };
    assert_eq!(seed_route(&empty_chat, "p"), None);
    let empty_file = Seed {
        open: Some("file:   ".into()),
        ..seed
    };
    assert_eq!(seed_route(&empty_file, "p"), None);
}

#[test]
fn scanned_pairing_accepts_qr_urls_and_deep_links() {
    use super::parse_scanned_pairing;

    let with_token = "  http://mac.tail1234.ts.net:4732/mobile?token=abc%20def  ";
    assert_eq!(
        parse_scanned_pairing(with_token).as_deref(),
        Ok("http://mac.tail1234.ts.net:4732/mobile?token=abc%20def")
    );
    assert_eq!(
        parse_scanned_pairing("http://100.64.0.10:4732/mobile").as_deref(),
        Ok("http://100.64.0.10:4732/mobile")
    );

    let inner = "http://100.64.0.1:4732/mobile?token=secret";
    let encoded = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("url", inner)
        .finish();
    assert_eq!(
        parse_scanned_pairing(&format!("zhuye://add?{encoded}")).as_deref(),
        Ok(inner)
    );
}

#[test]
fn scanned_pairing_rejects_invalid_or_unsafe_payloads() {
    use super::parse_scanned_pairing;

    assert!(parse_scanned_pairing("").is_err());
    assert!(parse_scanned_pairing("   ").is_err());
    assert!(parse_scanned_pairing("zhuye://open").is_err());
    assert!(parse_scanned_pairing("ftp://100.64.0.1:4732").is_err());
    assert!(parse_scanned_pairing("http://user:pass@100.64.0.1:4732").is_err());
    assert!(parse_scanned_pairing("http://100.64.0.1:4732/a\nb").is_err());
    assert!(parse_scanned_pairing("http://100.64.0.1:4732/\u{0007}").is_err());
    assert!(parse_scanned_pairing(&"a".repeat(2049)).is_err());
}

#[test]
fn scan_inbox_caps_queue_and_preserves_order() {
    use super::scan::{ScanResult, push_scan_result, take_pending_scan};

    while take_pending_scan().is_some() {}
    for i in 0..6 {
        push_scan_result(ScanResult::Code(format!("http://100.64.0.{i}:4732")));
    }
    assert_eq!(
        take_pending_scan(),
        Some(ScanResult::Code("http://100.64.0.2:4732".into()))
    );
    assert_eq!(
        take_pending_scan(),
        Some(ScanResult::Code("http://100.64.0.3:4732".into()))
    );
    assert_eq!(
        take_pending_scan(),
        Some(ScanResult::Code("http://100.64.0.4:4732".into()))
    );
    assert_eq!(
        take_pending_scan(),
        Some(ScanResult::Code("http://100.64.0.5:4732".into()))
    );
    assert_eq!(take_pending_scan(), None);
}
