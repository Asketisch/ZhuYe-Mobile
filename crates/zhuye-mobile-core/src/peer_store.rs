//! 设备列表持久化：`peers.json`（应用数据目录，原子写、仅本用户可读）。
//!
//! 移动端口令由应用层系统密钥库（iOS Keychain / Android Keystore）托管，本模块只存设备元信息；
//! 桌面预览端仍可把口令存于 `0o600` 的 `peers.json`。

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::error::MobileError;
use crate::pairing::PeerConfig;

const STORE_FILE: &str = "peers.json";
const STORE_VERSION: u32 = 1;

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    peers: Vec<PeerConfig>,
}

/// 设备列表存储。
#[derive(Debug, Clone)]
pub struct PeerStore {
    path: PathBuf,
    /// 序列化同一实例内的读-改-写，避免并发 upsert / remove 相互覆盖。
    lock: Arc<Mutex<()>>,
}

impl PeerStore {
    /// 在 `dir` 下打开（必要时创建）`peers.json`。
    pub fn new(dir: impl AsRef<Path>) -> Result<Self, MobileError> {
        let dir = dir.as_ref();
        fs::create_dir_all(dir).map_err(|e| {
            MobileError::Storage(format!("创建数据目录失败 {}：{e}", dir.display()))
        })?;
        Ok(Self {
            path: dir.join(STORE_FILE),
            lock: Arc::new(Mutex::new(())),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 读取全部设备；文件不存在时返回空列表。
    pub fn load(&self) -> Result<Vec<PeerConfig>, MobileError> {
        match fs::read(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(storage_err("读取设备列表失败", &self.path, &e)),
            Ok(bytes) => {
                let file: StoreFile = serde_json::from_slice(&bytes).map_err(|e| {
                    MobileError::Storage(format!("设备列表文件已损坏 {}：{e}", self.path.display()))
                })?;
                Ok(file.peers)
            }
        }
    }

    /// 原子写入全部设备（先以 0600 写唯一临时文件再 rename，失败时清理临时文件）。
    pub fn save(&self, peers: &[PeerConfig]) -> Result<(), MobileError> {
        let file = StoreFile {
            version: STORE_VERSION,
            peers: peers.to_vec(),
        };
        let bytes = serde_json::to_vec_pretty(&file)?;
        let tmp = self
            .path
            .with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4()));
        let write = || -> std::io::Result<()> {
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp)?;
            let res = (|| -> std::io::Result<()> {
                f.write_all(&bytes)?;
                f.sync_all()?;
                drop(f);
                fs::rename(&tmp, &self.path)?;
                if let Some(parent) = self.path.parent()
                    && let Ok(dir) = fs::File::open(parent)
                {
                    let _ = dir.sync_all();
                }
                Ok(())
            })();
            if res.is_err() {
                let _ = fs::remove_file(&tmp);
            }
            res
        };
        write().map_err(|e| storage_err("保存设备列表失败", &self.path, &e))
    }

    /// 新增或按 `id` 覆盖一台设备，返回更新后的列表。
    pub fn upsert(&self, peer: &PeerConfig) -> Result<Vec<PeerConfig>, MobileError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut peers = self.load()?;
        match peers.iter_mut().find(|p| p.id == peer.id) {
            Some(slot) => *slot = peer.clone(),
            None => peers.push(peer.clone()),
        }
        self.save(&peers)?;
        Ok(peers)
    }

    /// 删除指定设备，返回更新后的列表。
    pub fn remove(&self, id: &str) -> Result<Vec<PeerConfig>, MobileError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut peers = self.load()?;
        peers.retain(|p| p.id != id);
        self.save(&peers)?;
        Ok(peers)
    }
}

fn storage_err(action: &str, path: &Path, e: &std::io::Error) -> MobileError {
    MobileError::Storage(format!("{action} {}：{e}", path.display()))
}

#[cfg(test)]
mod tests {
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
}
