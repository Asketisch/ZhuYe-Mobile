//! `PeerClient`：桌面端 Sidecar HTTP 接口封装。
//!
//! 路由与上游 `crates/remote-host/src/server/{mod,mobile_api}.rs` 一一对应：
//! `/status`（握手）、`/mobile/api/{bootstrap,live-sessions,sessions/*}`、`/v1/{workspaces,sessions,fs,search,git}`。
//! 鉴权统一走 `Authorization: Bearer`（含原生 WebSocket 握手请求头，避免口令进入 URL / 日志）。

use std::fmt;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use zhuye_protocol::SessionInfo;

use crate::error::MobileError;
use crate::http_limit::{
    MAX_DIFF_BYTES, MAX_ERROR_BYTES, MAX_FILE_BYTES, MAX_META_BYTES, MAX_SEARCH_BYTES,
    MAX_SNAPSHOT_BYTES, read_error_text, read_text_limited,
};
use crate::pairing::{PeerConfig, to_ws_base_url};
use crate::protocol::{
    BootstrapInfo, DirListing, FileContent, FileSearchResult, GitLogEntry, GitStatus,
    LiveSessionSummary, SessionSnapshot, SharedWorkspaceEntry, StatusInfo, text_from,
};

/// 常规查询（握手、列表）超时，对齐上游 `p2p_fast_client`（10s / 连接 6s）。
const FAST_TIMEOUT: Duration = Duration::from_secs(10);
/// 写操作与较重查询超时，对齐上游 `p2p_ops_client`（25s / 连接 6s）。
const OPS_TIMEOUT: Duration = Duration::from_secs(25);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// 「测试连接」的结果：握手状态、可选的桌面端身份与往返耗时。
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeReport {
    pub status: StatusInfo,
    /// 桌面端关闭「移动端 Web 控制端点」或版本过旧时为 `None`。
    pub bootstrap: Option<BootstrapInfo>,
    pub latency_ms: u64,
}

/// 一台桌面端的 HTTP 客户端。
#[derive(Clone)]
pub struct PeerClient {
    base_url: String,
    token: Option<String>,
    http: reqwest::Client,
}

impl fmt::Debug for PeerClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeerClient")
            .field("base_url", &self.base_url)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

fn build_client() -> Result<reqwest::Client, MobileError> {
    reqwest::Client::builder()
        // 对端只会是用户配置的 Tailscale / 局域网地址，与上游一致不走系统 HTTP 代理。
        .no_proxy()
        // 禁止自动跟随重定向，防止异常对端将 Authorization Bearer 口令转发至第三方地址。
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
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
            _ => {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0f) as usize] as char);
            }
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
        let base_url = base_url.trim().trim_end_matches('/');
        if to_ws_base_url(base_url).is_none() {
            return Err(MobileError::InvalidInput(
                "桌面端地址必须以 http:// 或 https:// 开头".into(),
            ));
        }
        let parsed = url::Url::parse(base_url)
            .map_err(|_| MobileError::InvalidInput("无效的桌面端地址".into()))?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(MobileError::InvalidInput(
                "桌面端地址缺少有效主机名或 IP".into(),
            ));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(MobileError::InvalidInput(
                "桌面端地址不能包含用户名或密码".into(),
            ));
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(MobileError::InvalidInput(
                "桌面端地址不能包含查询参数或片段".into(),
            ));
        }
        Ok(Self {
            base_url: base_url.to_string(),
            token: token
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
            http: build_client()?,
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

    async fn send_text(
        &self,
        req: reqwest::RequestBuilder,
        max_bytes: usize,
    ) -> Result<String, MobileError> {
        let resp = self.auth(req).send().await?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let text = read_error_text(resp, MAX_ERROR_BYTES).await;
            return Err(MobileError::from_http(status, &text));
        }
        read_text_limited(resp, max_bytes).await
    }

    async fn send(
        &self,
        req: reqwest::RequestBuilder,
        max_bytes: usize,
    ) -> Result<Value, MobileError> {
        let text = self.send_text(req, max_bytes).await?;
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(MobileError::from)
    }

    async fn send_as<T: DeserializeOwned>(
        &self,
        req: reqwest::RequestBuilder,
        max_bytes: usize,
    ) -> Result<T, MobileError> {
        let text = self.send_text(req, max_bytes).await?;
        serde_json::from_str(&text).map_err(MobileError::from)
    }

    async fn post<B: Serialize>(
        &self,
        path: &str,
        body: &B,
        max_bytes: usize,
    ) -> Result<Value, MobileError> {
        self.send(
            self.http
                .post(self.url(path))
                .timeout(OPS_TIMEOUT)
                .json(body),
            max_bytes,
        )
        .await
    }

    async fn post_as<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        max_bytes: usize,
    ) -> Result<T, MobileError> {
        self.send_as(
            self.http
                .post(self.url(path))
                .timeout(OPS_TIMEOUT)
                .json(body),
            max_bytes,
        )
        .await
    }

    async fn get_as<T: DeserializeOwned>(
        &self,
        path: &str,
        max_bytes: usize,
    ) -> Result<T, MobileError> {
        self.send_as(
            self.http.get(self.url(path)).timeout(FAST_TIMEOUT),
            max_bytes,
        )
        .await
    }

    /// `GET /status`：握手。
    pub async fn status(&self) -> Result<StatusInfo, MobileError> {
        self.get_as("/status", MAX_META_BYTES).await
    }

    /// 握手 + 身份（`/mobile/api/bootstrap` 返回 404 时降级为 `None`），并记录 `/status` 往返耗时。
    pub async fn probe(&self) -> Result<ProbeReport, MobileError> {
        let started = Instant::now();
        let status = self.status().await?;
        let latency_ms = started.elapsed().as_millis() as u64;
        let bootstrap = if status.mobile_web_enabled {
            match self.bootstrap().await {
                Ok(info) => Some(info),
                Err(MobileError::Http { status: 404, .. }) => None,
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        Ok(ProbeReport {
            status,
            bootstrap,
            latency_ms,
        })
    }

    /// `GET /mobile/api/bootstrap`。
    pub async fn bootstrap(&self) -> Result<BootstrapInfo, MobileError> {
        self.get_as("/mobile/api/bootstrap", MAX_META_BYTES).await
    }

    /// `GET /mobile/api/live-sessions`。
    pub async fn live_sessions(&self) -> Result<Vec<LiveSessionSummary>, MobileError> {
        self.get_as("/mobile/api/live-sessions", MAX_META_BYTES)
            .await
    }

    /// `GET /v1/workspaces`。
    pub async fn workspaces(&self) -> Result<Vec<SharedWorkspaceEntry>, MobileError> {
        self.get_as("/v1/workspaces", MAX_META_BYTES).await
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
        self.get_as(&path, MAX_SEARCH_BYTES).await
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
        self.get_as(&path, MAX_SNAPSHOT_BYTES).await
    }

    /// `POST /v1/fs/list {workspace, path, max_depth}`。
    pub async fn fs_list(
        &self,
        workspace: &str,
        path: Option<&str>,
        max_depth: Option<usize>,
    ) -> Result<DirListing, MobileError> {
        self.post_as(
            "/v1/fs/list",
            &serde_json::json!({ "workspace": workspace, "path": path, "max_depth": max_depth }),
            MAX_SEARCH_BYTES,
        )
        .await
    }

    /// `POST /v1/fs/read {workspace, path}`。
    pub async fn fs_read(&self, workspace: &str, path: &str) -> Result<FileContent, MobileError> {
        self.post_as(
            "/v1/fs/read",
            &serde_json::json!({ "workspace": workspace, "path": path }),
            MAX_FILE_BYTES,
        )
        .await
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
                MAX_META_BYTES,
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
        self.post_as(
            "/v1/search",
            &serde_json::json!({ "workspace": workspace, "query": query, "max_results": max_results }),
            MAX_SEARCH_BYTES,
        )
        .await
    }

    /// `POST /v1/git/status {workspace}`。
    pub async fn git_status(&self, workspace: &str) -> Result<GitStatus, MobileError> {
        self.post_as(
            "/v1/git/status",
            &serde_json::json!({ "workspace": workspace }),
            MAX_META_BYTES,
        )
        .await
    }

    /// `POST /v1/git/working-diff {workspace}`。
    pub async fn git_working_diff(&self, workspace: &str) -> Result<String, MobileError> {
        let v = self
            .post(
                "/v1/git/working-diff",
                &serde_json::json!({ "workspace": workspace }),
                MAX_DIFF_BYTES,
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
        self.post_as(
            "/v1/git/log",
            &serde_json::json!({ "workspace": workspace, "limit": limit }),
            MAX_META_BYTES,
        )
        .await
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
            MAX_META_BYTES,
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
                MAX_META_BYTES,
            )
            .await?;
        Ok(text_from(&v))
    }

    /// 生成不包含口令的 WebSocket 地址：`http` → `ws`、`https` → `wss`。
    pub fn ws_url(&self, path: &str, params: &[(&str, String)]) -> String {
        let mut url =
            to_ws_base_url(&self.base_url).unwrap_or_else(|| format!("ws://{}", self.base_url));
        url.push_str(path);
        for (k, v) in params {
            append_param(&mut url, k, v);
        }
        url
    }

    /// 构造带可选 `Authorization: Bearer` 请求头的原生 WebSocket 握手请求。
    pub fn ws_request(
        &self,
        path: &str,
        params: &[(&str, String)],
    ) -> Result<tokio_tungstenite::tungstenite::handshake::client::Request, MobileError> {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let url = self.ws_url(path, params);
        let mut req = url
            .into_client_request()
            .map_err(|e| MobileError::InvalidInput(format!("构造 WebSocket 请求失败：{e}")))?;
        if let Some(tok) = &self.token {
            let val = format!("Bearer {tok}")
                .parse()
                .map_err(|e| MobileError::InvalidInput(format!("无效的访问口令请求头：{e}")))?;
            req.headers_mut().insert("Authorization", val);
        }
        Ok(req)
    }
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
