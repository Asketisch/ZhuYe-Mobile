//! `PeerStore` 持久化与文件权限单元测试。

use super::PeerStore;
use crate::pairing::{PairingDraft, PeerConfig};

fn draft(base: &str) -> PairingDraft {
    PairingDraft {
        base_url: base.into(),
        auth_token: None,
        host_label: "host".into(),
    }
}

#[test]
fn load_returns_empty_when_missing() {
    let dir = tempfile::tempdir().unwrap();
    let store = PeerStore::new(dir.path()).unwrap();
    assert!(store.load().unwrap().is_empty());
}

#[test]
fn upsert_remove_persist_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let a = PeerConfig::from_draft(&draft("http://a:4732"), None);
    let b = PeerConfig::from_draft(&draft("http://b:4732"), Some("B"));

    {
        let store = PeerStore::new(dir.path()).unwrap();
        assert_eq!(store.upsert(&a).unwrap().len(), 1);
        assert_eq!(store.upsert(&b).unwrap().len(), 2);
    }
    let store = PeerStore::new(dir.path()).unwrap();
    let mut peers = store.load().unwrap();
    assert_eq!(peers.len(), 2);

    let mut b2 = b.clone();
    b2.label = "B2".into();
    b2.auth_token = Some("tok".into());
    peers = store.upsert(&b2).unwrap();
    assert_eq!(peers.len(), 2);
    assert_eq!(peers[1].label, "B2");
    assert_eq!(peers[1].auth_token.as_deref(), Some("tok"));

    peers = store.remove(&a.id).unwrap();
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].id, b.id);
}

#[test]
fn token_file_is_user_readable_only() {
    let dir = tempfile::tempdir().unwrap();
    let store = PeerStore::new(dir.path()).unwrap();
    let mut peer = PeerConfig::from_draft(&draft("http://a:4732"), None);
    peer.auth_token = Some("secret".into());
    store.upsert(&peer).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(store.path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[test]
fn corrupted_file_reports_storage_error() {
    let dir = tempfile::tempdir().unwrap();
    let store = PeerStore::new(dir.path()).unwrap();
    std::fs::write(store.path(), b"{not json").unwrap();
    assert!(matches!(
        store.load(),
        Err(crate::error::MobileError::Storage(_))
    ));
}
