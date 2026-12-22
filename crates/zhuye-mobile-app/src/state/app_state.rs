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
    next_toast_id: u64,
}

impl AppState {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let _ = cx;
        let dir = crate::platform::data_dir();
        let runtime = RuntimeHandle::new().unwrap_or_else(|e| panic!("启动网络线程失败：{e}"));
        let (store, peers) = match PeerStore::new(&dir) {
            Ok(store) => {
                let peers = match store.load() {
                    Ok(peers) => peers,
                    Err(e) => {
                        log::warn!("设备清单读取失败，已另存损坏文件并从空列表启动：{e}");
                        quarantine(&store);
                        Vec::new()
                    }
                };
                (Some(store), peers)
            }
            Err(e) => {
                log::error!("打开数据目录失败，设备清单无法持久化：{e}");
                (None, Vec::new())
            }
        };
        Self {
            runtime,
            store,
            peers,
            status: HashMap::new(),
            toasts: Vec::new(),
            next_toast_id: 1,
        }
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
        self.peers = store.upsert(&peer)?;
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
        self.peers = store.remove(peer_id)?;
        self.status.remove(peer_id);
        cx.notify();
        Ok(())
    }

    /// 记录某设备的 `/status` 结果（添加设备测试连接、打开设备详情时刷新）。
    pub fn note_status(&mut self, peer_id: &str, status: StatusInfo, cx: &mut Context<Self>) {
        self.status.insert(peer_id.to_owned(), status);
        cx.notify();
    }

    pub fn status(&self, peer_id: &str) -> Option<&StatusInfo> {
        self.status.get(peer_id)
    }

    /// 桌面端是否允许远程写入。尚未拿到状态时按允许处理，由具体请求的失败来纠正。
    pub fn can_write(&self, peer_id: &str) -> bool {
        self.status
            .get(peer_id)
            .is_none_or(|s| s.allow_remote_write)
    }

    /// 桌面端是否开启了移动端 Web 控制端点（`/mobile/api/*`）。
    pub fn mobile_web_enabled(&self, peer_id: &str) -> bool {
        self.status
            .get(peer_id)
            .is_none_or(|s| s.mobile_web_enabled)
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
