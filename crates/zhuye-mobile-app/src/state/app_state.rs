//! 应用级状态：网络运行时、设备清单、各设备的能力快照与轻提示。

use std::collections::HashMap;
use std::time::Duration;

use gpui::Context;
use zhuye_mobile_core::{
    MobileError, PeerClient, PeerConfig, PeerStore, RuntimeHandle, protocol::StatusInfo,
};

/// 轻提示停留时长。
const TOAST_DURATION: Duration = Duration::from_millis(3200);
/// 同时展示的轻提示上限，避免连续报错堆满屏幕。
const MAX_TOASTS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub id: u64,
    pub level: ToastLevel,
    pub message: String,
}

pub struct AppState {
    pub runtime: RuntimeHandle,
    /// `None` 表示数据目录不可用：设备清单只存在内存里，保存会报错。
    store: Option<PeerStore>,
    pub peers: Vec<PeerConfig>,
    /// 各设备最近一次 `/status` 或 bootstrap 的结果：决定只读与否、是否启用移动端端点。
    pub status: HashMap<String, StatusInfo>,
    pub toasts: Vec<Toast>,
    /// 启动期间发现的非致命问题（数据目录不可用、密钥库迁移或解密失败等），由导航壳弹出提示。
    pub startup_warnings: Vec<String>,
    next_toast_id: u64,
}

impl AppState {
    pub fn new(runtime: RuntimeHandle, cx: &mut Context<Self>) -> Self {
        let _ = cx;
        let mut startup_warnings = Vec::new();
        let (store, mut peers) = match crate::platform::data_dir() {
            Ok(dir) => match PeerStore::new(&dir) {
                Ok(store) => {
                    let peers = match store.load() {
                        Ok(peers) => peers,
                        Err(e) => {
                            log::warn!("设备清单读取失败，已另存损坏文件并从空列表启动：{e}");
                            quarantine(&store);
                            startup_warnings.push("设备清单已损坏，已备份并从空列表启动".into());
                            Vec::new()
                        }
                    };
                    (Some(store), peers)
                }
                Err(e) => {
                    log::error!("打开数据目录失败，设备清单无法持久化：{e}");
                    startup_warnings.push(format!("无法打开数据目录，设备变更无法保存：{e}"));
                    (None, Vec::new())
                }
            },
            Err(e) => {
                log::error!("获取数据目录失败，设备清单无法持久化：{e}");
                startup_warnings.push(format!("{e}，设备变更无法持久化"));
                (None, Vec::new())
            }
        };
        if let Some(store) = store.as_ref() {
            hydrate_and_migrate_tokens(store, &mut peers, &mut startup_warnings);
        }
        Self {
            runtime,
            store,
            peers,
            status: HashMap::new(),
            toasts: Vec::new(),
            startup_warnings,
            next_toast_id: 1,
        }
    }

    pub fn take_startup_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.startup_warnings)
    }

    pub fn peer(&self, peer_id: &str) -> Option<PeerConfig> {
        self.peers.iter().find(|p| p.id == peer_id).cloned()
    }

    /// 面向某设备的 HTTP 客户端。
    pub fn client(&self, peer_id: &str) -> Result<PeerClient, MobileError> {
        let peer = self
            .peer(peer_id)
            .ok_or_else(|| MobileError::InvalidInput("设备不存在或已被删除".into()))?;
        PeerClient::new(&peer)
    }

    pub fn upsert_peer(
        &mut self,
        peer: PeerConfig,
        cx: &mut Context<Self>,
    ) -> Result<(), MobileError> {
        let Some(store) = &self.store else {
            return Err(MobileError::Storage("数据目录不可用，无法保存设备".into()));
        };
        use crate::platform::token_store;
        upsert_peer_with(
            store,
            &mut self.peers,
            peer,
            token_store::is_secure_backed(),
            token_store::save_token,
            token_store::delete_token,
        )?;
        cx.notify();
        Ok(())
    }

    pub fn remove_peer(
        &mut self,
        peer_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), MobileError> {
        let Some(store) = &self.store else {
            return Err(MobileError::Storage("数据目录不可用，无法保存设备".into()));
        };
        store.remove(peer_id)?;
        if let Err(e) = crate::platform::token_store::delete_token(peer_id) {
            log::warn!("清理设备口令失败（{peer_id}）：{e}");
        }
        self.peers.retain(|p| p.id != peer_id);
        self.status.remove(peer_id);
        cx.notify();
        Ok(())
    }

    /// 记录某设备的 `/status` 结果（添加设备测试连接、打开设备详情或直达页面时刷新）。
    pub fn note_status(&mut self, peer_id: &str, status: StatusInfo, cx: &mut Context<Self>) {
        self.status.insert(peer_id.to_owned(), status);
        cx.notify();
    }

    pub fn status(&self, peer_id: &str) -> Option<&StatusInfo> {
        self.status.get(peer_id)
    }

    /// 是否已获取过桌面端 `/status`（区分「检测中」与「确认只读 / 关闭」）。
    pub fn status_known(&self, peer_id: &str) -> bool {
        self.status.contains_key(peer_id)
    }

    /// 桌面端是否允许远程写入。同时要求工作区共享与远程写入均开启；未知状态按只读处理（fail-closed）。
    pub fn can_write(&self, peer_id: &str) -> bool {
        self.status
            .get(peer_id)
            .is_some_and(|s| s.share_workspaces && s.allow_remote_write)
    }

    /// 桌面端是否开启了移动端 Web 控制端点（`/mobile/api/*`）。未知状态先按 false，待 `/status` 返回后启用。
    pub fn mobile_web_enabled(&self, peer_id: &str) -> bool {
        self.status
            .get(peer_id)
            .is_some_and(|s| s.mobile_web_enabled)
    }

    pub fn toast(&mut self, level: ToastLevel, message: impl Into<String>, cx: &mut Context<Self>) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(Toast {
            id,
            level,
            message: message.into(),
        });
        if self.toasts.len() > MAX_TOASTS {
            let overflow = self.toasts.len() - MAX_TOASTS;
            self.toasts.drain(0..overflow);
        }
        cx.notify();
        // 到点自动消失；壳在 AppState 变化时会重绘。
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_DURATION).await;
            let _ = this.update(cx, |this, cx| {
                this.toasts.retain(|t| t.id != id);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toast_error(&mut self, err: &MobileError, cx: &mut Context<Self>) {
        // 轻提示几秒就消失，错误同时进日志便于排查。
        log::warn!("界面提示错误：{err}");
        self.toast(ToastLevel::Error, err.to_string(), cx);
    }
}

/// 把读不出来的清单改名留存，下一次保存会写出新文件。
fn quarantine(store: &PeerStore) {
    let path = store.path();
    let backup = path.with_extension(format!(
        "json.corrupt-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default()
    ));
    if let Err(e) = std::fs::rename(path, &backup) {
        log::warn!("另存损坏的设备清单失败：{e}");
    }
}

fn strip_token(peer: &PeerConfig) -> PeerConfig {
    let mut meta = peer.clone();
    meta.auth_token = None;
    meta
}

/// 移动端先落盘剥离口令的 `peers.json`，成功后再写入或删除系统密钥库中的口令：
/// - 若 `peers.json` 落盘失败，不触碰系统密钥库，不会丢失或覆盖旧口令；
/// - 若密钥库写入失败，回滚 `peers.json` 元数据并拒绝降级明文落盘（M3）。
fn upsert_peer_with<S, D>(
    store: &PeerStore,
    peers: &mut Vec<PeerConfig>,
    peer: PeerConfig,
    is_secure_backed: bool,
    mut save_token: S,
    mut delete_token: D,
) -> Result<(), MobileError>
where
    S: FnMut(&str, &str) -> Result<(), String>,
    D: FnMut(&str) -> Result<(), String>,
{
    let prev_disk = peers.iter().find(|p| p.id == peer.id).map(strip_token);
    let disk_peer = if is_secure_backed {
        strip_token(&peer)
    } else {
        peer.clone()
    };
    store.upsert(&disk_peer)?;
    if is_secure_backed {
        let token = peer
            .auth_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty());
        match token {
            Some(tok) => {
                if let Err(e) = save_token(&peer.id, tok) {
                    let rollback = match prev_disk.as_ref() {
                        Some(prev) => store.upsert(prev).map(|_| ()),
                        None => store.remove(&peer.id).map(|_| ()),
                    };
                    if let Err(rb_err) = rollback {
                        log::warn!("回滚设备清单失败（{}）：{rb_err}", peer.id);
                    }
                    return Err(MobileError::Storage(format!(
                        "无法将口令安全保存到系统密钥库：{e}"
                    )));
                }
            }
            None => {
                if let Err(e) = delete_token(&peer.id) {
                    log::warn!("清除系统密钥库旧口令失败（{}）：{e}", peer.id);
                }
            }
        }
    }
    // 磁盘副本在移动端已剥离明文口令，因此内存列表保留完整 `peer`，避免覆盖掉其它设备的内存口令。
    match peers.iter_mut().find(|p| p.id == peer.id) {
        Some(slot) => *slot = peer,
        None => peers.push(peer),
    }
    Ok(())
}

/// 启动时从系统密钥库回填口令；若旧版 `peers.json` 仍存有明文口令，自动迁移并擦除明文。
fn hydrate_and_migrate_tokens(
    store: &PeerStore,
    peers: &mut [PeerConfig],
    warnings: &mut Vec<String>,
) {
    use crate::platform::token_store;
    migrate_tokens_with(
        store,
        peers,
        warnings,
        token_store::is_secure_backed(),
        token_store::save_token,
        token_store::load_token,
    );
}

/// 可测试的口令回填与迁移流程（方案 A，严格 fail-closed）：
///
/// 只要本次启动有任意条目成功迁入系统密钥库并触发写盘，落盘副本一律剥离全部明文口令，
/// 绝不把迁移失败条目的明文重新写回 `peers.json`（失败条目仅保留本次运行内存并提示重设）；
/// 若没有任何条目迁移成功，则不覆写原文件，留待下次启动重试。
fn migrate_tokens_with<S, L>(
    store: &PeerStore,
    peers: &mut [PeerConfig],
    warnings: &mut Vec<String>,
    is_secure_backed: bool,
    mut save_token: S,
    mut load_token: L,
) where
    S: FnMut(&str, &str) -> Result<(), String>,
    L: FnMut(&str) -> Result<Option<String>, String>,
{
    if !is_secure_backed {
        return;
    }
    let mut migrated = false;
    let mut disk_peers = Vec::with_capacity(peers.len());
    for peer in peers.iter_mut() {
        let legacy = peer
            .auth_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned);
        if let Some(tok) = legacy {
            match save_token(&peer.id, &tok) {
                Ok(()) => {
                    migrated = true;
                }
                Err(e) => {
                    log::warn!("迁移设备口令到系统密钥库失败（{}）：{e}", peer.id);
                    warnings.push(format!(
                        "设备「{}」口令未迁入系统密钥库，本次仍可连接，重启后需重新扫码或补填：{e}",
                        peer.label
                    ));
                }
            }
        } else {
            match load_token(&peer.id) {
                Ok(Some(tok)) => peer.auth_token = Some(tok),
                Ok(None) => {}
                Err(e) => {
                    log::warn!("读取系统密钥库口令失败（{}）：{e}", peer.id);
                    warnings.push(format!(
                        "无法解密设备「{}」的已存口令，请重新扫码或补填：{e}",
                        peer.label
                    ));
                }
            }
        }
        disk_peers.push(strip_token(peer));
    }
    if migrated {
        if let Err(e) = store.save(&disk_peers) {
            log::warn!("迁移口令后更新 peers.json 失败：{e}");
        }
    }
}

#[cfg(test)]
#[path = "app_state_tests.rs"]
mod tests;
