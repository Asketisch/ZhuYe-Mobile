//! 配对解析测试：夹具取自上游 `remote_mobile_card.rs#derive_mobile_url` 生成的链接形态。

use super::{PeerConfig, has_explicit_port, parse_pairing_input};

#[test]
fn parses_qr_link_with_token() {
    let d =
        parse_pairing_input("  http://demon-mac.tail1234.ts.net.:4732/mobile?token=abc%20def  \n")
            .unwrap();
    assert_eq!(d.base_url, "http://demon-mac.tail1234.ts.net:4732");
    assert_eq!(d.auth_token.as_deref(), Some("abc def"));
    assert_eq!(d.host_label, "demon-mac.tail1234.ts.net");
}

#[test]
fn parses_qr_link_with_cgnat_ip_without_token() {
    let d = parse_pairing_input("http://100.107.6.115:4732/mobile").unwrap();
    assert_eq!(d.base_url, "http://100.107.6.115:4732");
    assert!(d.auth_token.is_none());
    assert_eq!(d.host_label, "100.107.6.115");
}

#[test]
fn parses_bare_ipv4_with_default_port() {
    let d = parse_pairing_input("100.107.6.115").unwrap();
    assert_eq!(d.base_url, "http://100.107.6.115:4732");
}

#[test]
fn parses_bare_host_port() {
    let d = parse_pairing_input("demon-mac:4732").unwrap();
    assert_eq!(d.base_url, "http://demon-mac:4732");
}

#[test]
fn parses_bracketed_and_bare_ipv6() {
    let a = parse_pairing_input("[fd7a:115c:a1e0::1]:4732").unwrap();
    assert_eq!(a.base_url, "http://[fd7a:115c:a1e0::1]:4732");
    let b = parse_pairing_input("fd7a:115c:a1e0::1").unwrap();
    assert_eq!(b.base_url, "http://[fd7a:115c:a1e0::1]:4732");
    assert_eq!(b.host_label, "fd7a:115c:a1e0::1");
}

#[test]
fn https_without_port_keeps_standard_port() {
    let d = parse_pairing_input("https://demon-mac.tail1234.ts.net/mobile").unwrap();
    assert_eq!(d.base_url, "https://demon-mac.tail1234.ts.net");
    assert!(d.auth_token.is_none());
}

#[test]
fn explicit_default_port_is_preserved() {
    assert!(has_explicit_port("http://host:80/x"));
    assert!(!has_explicit_port("http://host/x"));
    assert!(has_explicit_port("https://[fd7a::1]:443/"));
    assert!(!has_explicit_port("http://[fd7a::1]/"));
    // 显式 `:80` 不会被改写成默认端口 4732；`Url` 会把默认端口规范化掉，`http://host` 即 80 端口。
    let d = parse_pairing_input("http://host:80").unwrap();
    assert_eq!(d.base_url, "http://host");
    let tls = parse_pairing_input("https://host:443/x").unwrap();
    assert_eq!(tls.base_url, "https://host");
}

#[test]
fn empty_token_query_is_dropped() {
    let d = parse_pairing_input("http://100.1.2.3:4732/mobile?token=").unwrap();
    assert!(d.auth_token.is_none());
}

#[test]
fn rejects_empty_control_and_bad_scheme() {
    assert!(parse_pairing_input("   ").is_err());
    assert!(parse_pairing_input("100.1.2.3\u{0007}:4732").is_err());
    assert!(parse_pairing_input("ftp://100.1.2.3:4732").is_err());
    assert!(parse_pairing_input("http://user:pass@100.1.2.3:4732").is_err());
}

#[test]
fn peer_config_builds_from_draft() {
    let d = parse_pairing_input("http://mac:4732/mobile?token=tok").unwrap();
    let peer = PeerConfig::from_draft(&d, Some("  我的 Mac "));
    assert_eq!(peer.label, "我的 Mac");
    assert_eq!(peer.auth_token.as_deref(), Some("tok"));
    assert!(peer.has_token());
    assert_eq!(peer.ws_base_url().as_deref(), Some("ws://mac:4732"));
    assert_eq!(peer.host_label(), "mac");
    assert!(!peer.id.is_empty());

    let fallback = PeerConfig::from_draft(&d, Some("  "));
    assert_eq!(fallback.label, "mac");

    let tls = parse_pairing_input("https://mac.ts.net").unwrap();
    let tls_peer = PeerConfig::from_draft(&tls, None);
    assert_eq!(tls_peer.ws_base_url().as_deref(), Some("wss://mac.ts.net"));
    assert!(!tls_peer.has_token());
}

#[test]
fn peer_config_roundtrips_through_json() {
    let d = parse_pairing_input("100.1.2.3").unwrap();
    let peer = PeerConfig::from_draft(&d, None);
    let json = serde_json::to_string(&peer).unwrap();
    let back: PeerConfig = serde_json::from_str(&json).unwrap();
    assert_eq!(back, peer);
}

#[test]
fn handles_empty_token_and_empty_port_and_query_scheme() {
    let d = parse_pairing_input("http://mac:4732/mobile?token=&token=real").unwrap();
    assert_eq!(d.auth_token.as_deref(), Some("real"));

    let d = parse_pairing_input("http://mac:/mobile").unwrap();
    assert_eq!(d.base_url, "http://mac:4732");

    let d = parse_pairing_input("100.1.2.3/mobile?next=http://example.com").unwrap();
    assert_eq!(d.base_url, "http://100.1.2.3:4732");
}

#[test]
fn debug_redacts_tokens() {
    let d = parse_pairing_input("http://mac:4732/mobile?token=supersecret").unwrap();
    let peer = PeerConfig::from_draft(&d, None);
    assert!(!format!("{d:?}").contains("supersecret"));
    assert!(!format!("{peer:?}").contains("supersecret"));
}
