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
