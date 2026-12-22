//! `PeerClient`：桌面端 Sidecar HTTP 接口封装。
//!
//! 路由与上游 `crates/remote-host/src/server/{mod,mobile_api}.rs` 一一对应：
//! `/status`（握手）、`/mobile/api/{bootstrap,live-sessions,sessions/*}`、`/v1/{workspaces,sessions,fs,search,git}`。
//! 鉴权统一走 `Authorization: Bearer`；WebSocket 的 URL 由 [`PeerClient::ws_url`] 生成（令牌放在 query）。

use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use zhuye_protocol::SessionInfo;

use crate::error::MobileError;
use crate::pairing::PeerConfig;
use crate::protocol::{
    BootstrapInfo, DirListing, FileContent, FileSearchResult, GitLogEntry, GitStatus,
    LiveSessionSummary, SessionSnapshot, SharedWorkspaceEntry, StatusInfo, text_from,
};

/// 常规查询（握手、列表）超时，对齐上游 `p2p_fast_client`（10s / 连接 6s）。
const FAST_TIMEOUT: Duration = Duration::from_secs(10);
/// 写操作与较重查询超时，对齐上游 `p2p_ops_client`（25s / 连接 6s）。
const OPS_TIMEOUT: Duration = Duration::from_secs(25);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);

/// 「测试连接」的结果：握手状态、可选的桌面端身份与往返耗时。
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeReport {
    pub status: StatusInfo,
    /// 桌面端关闭「移动端 Web 控制端点」或版本过旧时为 `None`。
    pub bootstrap: Option<BootstrapInfo>,
    pub latency_ms: u64,
}

/// 一台桌面端的 HTTP 客户端。
#[derive(Debug, Clone)]
pub struct PeerClient {
    base_url: String,
    token: Option<String>,
    fast: reqwest::Client,
    ops: reqwest::Client,
}

fn build_client(timeout: Duration) -> Result<reqwest::Client, MobileError> {
    reqwest::Client::builder()
        // 对端只会是用户配置的 Tailscale / 局域网地址，与上游一致不走系统 HTTP 代理。
        .no_proxy()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(timeout)
        .user_agent(concat!("zhuye-mobile/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(MobileError::from)
}

/// URL query 参数百分号编码（与上游 `p2p/client.rs#encode_query_val` 一致）。
pub fn encode_query_val(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn append_param(url: &mut String, key: &str, value: &str) {
    url.push(if url.contains('?') { '&' } else { '?' });
    url.push_str(key);
    url.push('=');
    url.push_str(&encode_query_val(value));
}

impl PeerClient {
    pub fn new(peer: &PeerConfig) -> Result<Self, MobileError> {
        Self::with_endpoint(&peer.base_url, peer.auth_token.as_deref())
    }

    pub fn with_endpoint(base_url: &str, token: Option<&str>) -> Result<Self, MobileError> {
        Ok(Self {
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            token: token
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
            fast: build_client(FAST_TIMEOUT)?,
            ops: build_client(OPS_TIMEOUT)?,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    fn auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.token {
            Some(tok) => req.bearer_auth(tok),
            None => req,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Value, MobileError> {
        let resp = self.auth(req).send().await?;
        let status = resp.status().as_u16();
        let text = resp.text().await?;
        if !(200..300).contains(&status) {
            return Err(MobileError::from_http(status, &text));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(MobileError::from)
    }

    async fn get(&self, path: &str) -> Result<Value, MobileError> {
        self.send(self.fast.get(self.url(path))).await
    }

    async fn post<B: Serialize>(&self, path: &str, body: &B) -> Result<Value, MobileError> {
        self.send(self.ops.post(self.url(path)).json(body)).await
    }

    async fn get_as<T: DeserializeOwned>(&self, path: &str) -> Result<T, MobileError> {
        let v = self.get(path).await?;
        serde_json::from_value(v).map_err(MobileError::from)
    }

    /// `GET /status`：握手。
    pub async fn status(&self) -> Result<StatusInfo, MobileError> {
        self.get_as("/status").await
    }

    /// 握手 + 身份（`/mobile/api/bootstrap` 不可用时降级为 `None`），并记录往返耗时。
    pub async fn probe(&self) -> Result<ProbeReport, MobileError> {
        let started = Instant::now();
        let status = self.status().await?;
        let bootstrap = if status.mobile_web_enabled {
            self.bootstrap().await.ok()
        } else {
            None
        };
        Ok(ProbeReport {
            status,
            bootstrap,
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// `GET /mobile/api/bootstrap`。
    pub async fn bootstrap(&self) -> Result<BootstrapInfo, MobileError> {
        self.get_as("/mobile/api/bootstrap").await
    }

    /// `GET /mobile/api/live-sessions`。
    pub async fn live_sessions(&self) -> Result<Vec<LiveSessionSummary>, MobileError> {
        self.get_as("/mobile/api/live-sessions").await
    }

    /// `GET /v1/workspaces`。
    pub async fn workspaces(&self) -> Result<Vec<SharedWorkspaceEntry>, MobileError> {
        self.get_as("/v1/workspaces").await
    }

    /// `GET /v1/sessions?workspace=&limit=&offset=`。
    pub async fn sessions(
        &self,
        workspace: Option<&str>,
        limit: Option<usize>,
        offset: Option<usize>,
    ) -> Result<Vec<SessionInfo>, MobileError> {
        let mut path = String::from("/v1/sessions");
        if let Some(ws) = workspace.map(str::trim).filter(|w| !w.is_empty()) {
            append_param(&mut path, "workspace", ws);
        }
        if let Some(l) = limit {
            append_param(&mut path, "limit", &l.to_string());
        }
        if let Some(o) = offset {
            append_param(&mut path, "offset", &o.to_string());
        }
        self.get_as(&path).await
    }

    /// `GET /mobile/api/sessions/{sid}/snapshot?workspace=`。
    pub async fn session_snapshot(
        &self,
        sid: &str,
        workspace: Option<&str>,
    ) -> Result<SessionSnapshot, MobileError> {
        let mut path = format!("/mobile/api/sessions/{}/snapshot", encode_query_val(sid));
        if let Some(ws) = workspace.map(str::trim).filter(|w| !w.is_empty()) {
            append_param(&mut path, "workspace", ws);
        }
        self.get_as(&path).await
    }

    /// `POST /v1/fs/list {workspace, path, max_depth}`。
    pub async fn fs_list(
        &self,
        workspace: &str,
        path: Option<&str>,
        max_depth: Option<usize>,
    ) -> Result<DirListing, MobileError> {
        let v = self
            .post(
                "/v1/fs/list",
                &serde_json::json!({ "workspace": workspace, "path": path, "max_depth": max_depth }),
            )
            .await?;
        serde_json::from_value(v).map_err(MobileError::from)
    }

    /// `POST /v1/fs/read {workspace, path}`。
    pub async fn fs_read(&self, workspace: &str, path: &str) -> Result<FileContent, MobileError> {
        let v = self
            .post(
                "/v1/fs/read",
                &serde_json::json!({ "workspace": workspace, "path": path }),
            )
            .await?;
        serde_json::from_value(v).map_err(MobileError::from)
    }

    /// `POST /v1/fs/write {workspace, path, content}`（需要 `allow_remote_write`）。
    pub async fn fs_write(
        &self,
        workspace: &str,
        path: &str,
        content: &str,
    ) -> Result<String, MobileError> {
        let v = self
            .post(
                "/v1/fs/write",
                &serde_json::json!({ "workspace": workspace, "path": path, "content": content }),
            )
            .await?;
        Ok(text_from(&v))
    }

    /// `POST /v1/search {workspace, query, max_results}`。
    pub async fn search(
        &self,
        workspace: &str,
        query: &str,
        max_results: Option<usize>,
    ) -> Result<FileSearchResult, MobileError> {
        let v = self
            .post(
                "/v1/search",
                &serde_json::json!({ "workspace": workspace, "query": query, "max_results": max_results }),
            )
            .await?;
        serde_json::from_value(v).map_err(MobileError::from)
    }

    /// `POST /v1/git/status {workspace}`。
    pub async fn git_status(&self, workspace: &str) -> Result<GitStatus, MobileError> {
        let v = self
            .post(
                "/v1/git/status",
                &serde_json::json!({ "workspace": workspace }),
            )
            .await?;
        serde_json::from_value(v).map_err(MobileError::from)
    }

    /// `POST /v1/git/working-diff {workspace}`。
    pub async fn git_working_diff(&self, workspace: &str) -> Result<String, MobileError> {
        let v = self
            .post(
                "/v1/git/working-diff",
                &serde_json::json!({ "workspace": workspace }),
            )
            .await?;
        Ok(text_from(&v))
    }

    /// `POST /v1/git/log {workspace, limit}`。
    pub async fn git_log(
        &self,
        workspace: &str,
        limit: Option<usize>,
    ) -> Result<Vec<GitLogEntry>, MobileError> {
        let v = self
            .post(
                "/v1/git/log",
                &serde_json::json!({ "workspace": workspace, "limit": limit }),
            )
            .await?;
        serde_json::from_value(v).map_err(MobileError::from)
    }

    async fn git_paths(
        &self,
        route: &str,
        workspace: &str,
        paths: &[String],
    ) -> Result<Value, MobileError> {
        self.post(
            route,
            &serde_json::json!({ "workspace": workspace, "paths": paths }),
        )
        .await
    }

    /// `POST /v1/git/stage {workspace, paths}`；`paths` 为空表示全部。
    pub async fn git_stage(&self, workspace: &str, paths: &[String]) -> Result<Value, MobileError> {
        self.git_paths("/v1/git/stage", workspace, paths).await
    }

    /// `POST /v1/git/unstage {workspace, paths}`；`paths` 为空表示全部。
    pub async fn git_unstage(
        &self,
        workspace: &str,
        paths: &[String],
    ) -> Result<Value, MobileError> {
        self.git_paths("/v1/git/unstage", workspace, paths).await
    }

    /// `POST /v1/git/commit {workspace, message}`。
    pub async fn git_commit(&self, workspace: &str, message: &str) -> Result<String, MobileError> {
        let v = self
            .post(
                "/v1/git/commit",
                &serde_json::json!({ "workspace": workspace, "message": message }),
            )
            .await?;
        Ok(text_from(&v))
    }

    /// 生成 WebSocket 地址：`http` → `ws`、`https` → `wss`，附带参数与（可选）令牌。
    pub fn ws_url(&self, path: &str, params: &[(&str, String)]) -> String {
        let mut url = match self.base_url.strip_prefix("https://") {
            Some(rest) => format!("wss://{rest}"),
            None => format!(
                "ws://{}",
                self.base_url
                    .strip_prefix("http://")
                    .unwrap_or(&self.base_url)
            ),
        };
        url.push_str(path);
        for (k, v) in params {
            append_param(&mut url, k, v);
        }
        if let Some(tok) = &self.token {
            append_param(&mut url, "token", tok);
        }
        url
    }
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
