//! `/status`、`/mobile/api/*`、`/v1/workspaces` 的响应类型。
//!
//! 来源（桌面仓库 `crates/remote-host/src/server/`）：`mod.rs#dispatch_http`（`/status` 为内联
//! `json!`）、`mobile_api.rs#dispatch_mobile_api`（bootstrap / live-sessions / snapshot）、
//! `remote-ipc/src/types_tailscale.rs`（`TailscaleTrustMode`、`SharedWorkspaceEntry`、
//! `LiveSessionSummary`）、`desktop-host/src/remote_ext/live_preview.rs`（`InFlightTurnPreview`）。

use serde::{Deserialize, Serialize};
use zhuye_protocol::{PendingInteraction, RolloutRecord};

/// Tailscale 跨设备来访鉴权策略（上游 `TailscaleTrustMode`，kebab-case）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TailscaleTrustMode {
    /// 校验来访 IP 属于 Tailnet 网段，并用 `tailscale whois` 验证同一账号后自动互信。
    #[default]
    SameUserAuto,
    /// 同账号校验之外同时要求 Bearer Token。
    SameUserPlusToken,
    /// 仅校验 Bearer Token（局域网 / 移动端模式）。
    TokenOnly,
    /// 上游新增而本端尚不认识的策略；按最严格处理（需要口令）。
    #[serde(other)]
    Unknown,
}

impl TailscaleTrustMode {
    /// 该模式下是否必须提供访问口令。
    pub fn requires_token(self) -> bool {
        matches!(
            self,
            Self::SameUserPlusToken | Self::TokenOnly | Self::Unknown
        )
    }

    /// 配置名，与桌面端设置项一致。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SameUserAuto => "same-user-auto",
            Self::SameUserPlusToken => "same-user-plus-token",
            Self::TokenOnly => "token-only",
            Self::Unknown => "unknown",
        }
    }
}

fn default_true() -> bool {
    true
}

/// `GET /status`：桌面端宿主与共享策略快照，作为连接握手。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StatusInfo {
    #[serde(default)]
    pub status: String,
    #[serde(default = "default_true")]
    pub ready: bool,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub active_agent: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default = "default_true")]
    pub share_workspaces: bool,
    #[serde(default = "default_true")]
    pub allow_remote_write: bool,
    /// 仅桌面版 Sidecar（v0.1.4+）带该字段；旧版缺省视为 false。
    #[serde(default)]
    pub mobile_web_enabled: bool,
    #[serde(default)]
    pub trust_mode: TailscaleTrustMode,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub submodule_version: String,
}

/// `GET /mobile/api/bootstrap`：桌面端身份与策略。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BootstrapInfo {
    #[serde(default)]
    pub host_name: String,
    #[serde(default)]
    pub dns_name: String,
    #[serde(default)]
    pub tailnet_name: String,
    #[serde(default)]
    pub ipv4: Vec<String>,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub submodule_version: String,
    #[serde(default = "default_true")]
    pub share_workspaces: bool,
    #[serde(default = "default_true")]
    pub allow_remote_write: bool,
    #[serde(default)]
    pub trust_mode: TailscaleTrustMode,
    #[serde(default)]
    pub auth_required: bool,
    /// 桌面端宿主状态原样保留（`ready` / `model` / `workspace` 等）。
    #[serde(default)]
    pub desktop: serde_json::Value,
}

/// 桌面端实时会话摘要（上游 `LiveSessionSummary`，camelCase）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSessionSummary {
    pub session_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub model: String,
    /// `foreground` | `background` | `hosted` | `remote`。
    #[serde(default)]
    pub slot: String,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub pending_count: usize,
    #[serde(default)]
    pub permission_mode: Option<String>,
    /// 仅当 `slot == "remote"` 时为 true：桌面端正在查看另一台远端主机，只能只读。
    #[serde(default)]
    pub readonly: bool,
}

/// 共享工作区摘要（上游 `SharedWorkspaceEntry`，字段名无 rename）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedWorkspaceEntry {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub last_used: u64,
    #[serde(default)]
    pub session_count: usize,
    #[serde(default)]
    pub is_current: bool,
}

/// 在途工具调用预览（上游 `ToolCallPreview`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolCallPreview {
    pub call_id: String,
    pub tool_name: String,
    pub done: bool,
    pub is_error: bool,
}

/// 在途回合预览（上游 `InFlightTurnPreview`）：移动端中途接入时立即可见的流式输出。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InFlightPreview {
    pub user_text: String,
    pub thinking_text: String,
    pub assistant_text: String,
    pub tool_calls: Vec<ToolCallPreview>,
}

/// `GET /mobile/api/sessions/{sid}/snapshot`（上游 `live_sessions::session_snapshot` 的内联 JSON）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSnapshot {
    pub session_id: String,
    pub title: Option<String>,
    pub slot: String,
    pub workspace: String,
    pub model: String,
    pub running: bool,
    pub permission_mode: Option<String>,
    pub records: Vec<RolloutRecord>,
    pub records_truncated: bool,
    pub pending_interactions: Vec<PendingInteraction>,
    pub in_flight_preview: Option<serde_json::Value>,
}

impl SessionSnapshot {
    /// 在途预览；缺失或结构不符时返回 `None`。
    pub fn in_flight(&self) -> Option<InFlightPreview> {
        self.in_flight_preview
            .as_ref()
            .and_then(|v| serde_json::from_value::<InFlightPreview>(v.clone()).ok())
    }
}

#[cfg(test)]
#[path = "dto_tests.rs"]
mod tests;
