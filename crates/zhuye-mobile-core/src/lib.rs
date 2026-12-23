//! 烛夜移动端核心：remote-connect Sidecar 的纯 Rust 客户端。
//!
//! 本 crate 零 GUI 依赖，可在宿主机（macOS）上直接 `cargo test`。所有网络 I/O 都跑在
//! [`runtime::RuntimeHandle`] 持有的独立 tokio 线程上，界面层只需等待结果：
//!
//! | 模块 | 职责 |
//! |---|---|
//! | [`pairing`] | 把桌面端二维码链接 / 裸地址归一为 [`pairing::PeerConfig`] |
//! | [`peer_store`] | 设备列表持久化（`peers.json`，原子写） |
//! | [`http`] | `PeerClient`：`/status`、`/mobile/api/*`、`/v1/*` 的 HTTP 封装 |
//! | [`ws`] | 会话流 `/v1/ws/session` 与终端流 `/v1/ws/pty` |
//! | [`ops`] | `zhuye_protocol::Submission` 构造器（与内嵌 PWA 发送的 Op 一致） |
//! | [`reducer`] | 事件归约：`WireEvent` / 会话快照 → 可直接渲染的聊天模型 |
//! | [`protocol`] | 与桌面端 `remote-ipc` 线格式一致的 DTO 镜像 |
//!
//! 鉴权与错误约定见 [`error::MobileError`]：`Display` 输出即用户可见的中文提示。

pub mod error;
pub mod http;
mod http_limit;
pub mod ops;
pub mod pairing;
pub mod peer_store;
pub mod protocol;
pub mod reducer;
pub mod runtime;
pub mod ws;

pub use error::MobileError;
pub use http::PeerClient;
pub use pairing::{PairingDraft, PeerConfig};
pub use peer_store::PeerStore;
pub use runtime::RuntimeHandle;

/// 当前 core 版本（与 Cargo 包版本一致）。
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn version_is_semver_like() {
        assert_eq!(version().split('.').count(), 3);
    }
}
