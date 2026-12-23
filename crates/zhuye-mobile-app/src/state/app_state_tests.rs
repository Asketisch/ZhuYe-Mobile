//! `AppState` 密钥库迁移单元测试（M3：迁移部分失败或全部失败均不得将明文写回磁盘）。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use zhuye_mobile_core::{PeerConfig, PeerStore};

use super::migrate_tokens_with;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn temp_dir() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "zhuye-mobile-m3-{}-{nanos}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn peer(id: &str, token: &str) -> PeerConfig {
    PeerConfig {
        id: id.into(),
        label: id.into(),
        base_url: format!("http://{id}.ts.net:4732"),
        auth_token: Some(token.into()),
        created_at_ms: 0,
    }
}

#[test]
fn partial_migration_failure_never_writes_plaintext_back_to_disk() {
    let dir = temp_dir();
    let store = PeerStore::new(&dir).unwrap();
    let mut peers = vec![peer("ok-peer", "TOK-OK"), peer("fail-peer", "TOK-FAIL")];
    store.save(&peers).unwrap();

    let mut saved: HashMap<String, String> = HashMap::new();
    let mut warnings = Vec::new();
    migrate_tokens_with(
        &store,
        &mut peers,
        &mut warnings,
        true,
        |id, tok| {
            if id == "ok-peer" {
                saved.insert(id.to_owned(), tok.to_owned());
                Ok(())
            } else {
                Err("Keystore 不可用".into())
            }
        },
        |_| Ok(None),
    );

    assert_eq!(saved.get("ok-peer").map(String::as_str), Some("TOK-OK"));
    assert_eq!(peers[0].auth_token.as_deref(), Some("TOK-OK"));
    assert_eq!(peers[1].auth_token.as_deref(), Some("TOK-FAIL"));
    assert_eq!(warnings.len(), 1);

    let disk_raw = std::fs::read_to_string(store.path()).unwrap();
    assert!(!disk_raw.contains("TOK-OK"), "{disk_raw}");
    assert!(!disk_raw.contains("TOK-FAIL"), "{disk_raw}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn total_migration_failure_keeps_original_file_untouched() {
    let dir = temp_dir();
    let store = PeerStore::new(&dir).unwrap();
    let mut peers = vec![peer("fail-a", "TOK-A")];
    store.save(&peers).unwrap();
    let before = std::fs::read_to_string(store.path()).unwrap();

    let mut warnings = Vec::new();
    migrate_tokens_with(
        &store,
        &mut peers,
        &mut warnings,
        true,
        |_, _| Err("Keystore 故障".into()),
        |_| Ok(None),
    );

    let after = std::fs::read_to_string(store.path()).unwrap();
    assert_eq!(before, after);
    assert_eq!(warnings.len(), 1);
    assert_eq!(peers[0].auth_token.as_deref(), Some("TOK-A"));

    let _ = std::fs::remove_dir_all(&dir);
}
