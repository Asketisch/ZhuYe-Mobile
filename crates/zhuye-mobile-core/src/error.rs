//! 统一错误类型：把连接、HTTP、解码与本地错误归并为带中文用户提示的 [`MobileError`]。
//!
//! 桌面端 Sidecar 的错误统一为 `{"error": "<英文原因>"}` + 状态码；这里按状态码与原因文本
//! 归类成用户能据此行动的中文提示（对应上游 `server/auth.rs`、`server/mod.rs` 的各条拒绝路径）。

use serde::de::DeserializeOwned;
use serde_json::Value;

/// remote-connect Sidecar 默认监听端口（与上游 `remote-ipc::DEFAULT_DAEMON_PORT` 一致）。
pub const DEFAULT_DAEMON_PORT: u16 = 4732;

/// 移动端核心的全部错误；`Display` 输出即用户可见提示。
#[derive(Debug, thiserror::Error)]
pub enum MobileError {
    /// DNS / TCP / TLS 握手等连接层失败。
    #[error("无法连接桌面端：{detail}")]
    Connect {
        detail: String,
        #[source]
        source: reqwest::Error,
    },
    /// 连接或读取超时。
    #[error(
        "连接桌面端超时：请确认桌面端已启用 remote-connect 扩展、端口一致，且手机 Tailscale 处于连接状态"
    )]
    Timeout,
    /// 对端返回非 2xx 状态；`message` 已按状态码与服务端 `{"error"}` 文本归类。
    #[error("{message}")]
    Http { status: u16, message: String },
    /// 对端响应不符合预期结构。
    #[error("解析桌面端响应失败：{0}")]
    Decode(String),
    /// 本地输入不合法（配对链接、地址等）。
    #[error("{0}")]
    InvalidInput(String),
    /// 本地存储读写失败。
    #[error("本地存储失败：{0}")]
    Storage(String),
    /// WebSocket 通道关闭或协议错误。
    #[error("{0}")]
    Stream(String),
    /// 桌面端响应体超过客户端安全上限。
    #[error("桌面端返回内容过大（超过 {}），已中止加载", format_byte_limit(*.limit_bytes))]
    ResponseTooLarge { limit_bytes: usize },
}

fn format_byte_limit(bytes: usize) -> String {
    const MIB: usize = 1024 * 1024;
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} MiB", bytes / MIB)
    } else if bytes >= 1024 && bytes.is_multiple_of(1024) {
        format!("{} KiB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

impl MobileError {
    /// 由 HTTP 状态码与响应体归类错误。`body` 为空时只按状态码归类。
    pub fn from_http(status: u16, body: &str) -> Self {
        let server = server_error_text(body);
        let message = match status {
            401 if server.contains("loopback") => {
                "回环地址也需要访问口令：桌面端要求 Bearer Token，请编辑设备并填写口令".to_string()
            }
            401 => "需要访问口令：桌面端要求 Bearer Token，请编辑设备并填写口令".to_string(),
            403 if server.contains("outside tailscale CGNAT") => {
                "来源地址不在 Tailscale 网段：请先在手机上连接 Tailscale 后重试".to_string()
            }
            403 if server.contains("user mismatch") => {
                "Tailscale 账号不一致：手机与桌面端登录的不是同一个账号".to_string()
            }
            403 if server.contains("self user_id unavailable") => {
                "桌面端无法确认 Tailscale 身份：请确认桌面端 Tailscale 已登录，或在桌面端改用「仅 Token」信任模式".to_string()
            }
            403 if server.contains("whois timed out")
                || server.contains("no tailscale binary candidate")
                || server.contains("tailscale whois failed")
                || (server.contains("spawn") && server.contains("whois")) =>
            {
                "桌面端 Tailscale 身份校验失败，请确认桌面端 Tailscale 运行正常".to_string()
            }
            403 if server.contains("cross-origin") => {
                "请求被桌面端的同源校验拦截".to_string()
            }
            403 => match match_server_reason(&server) {
                Some(translated) => translated.to_string(),
                None => format!("桌面端返回 HTTP 403{}", translated_suffix(&server)),
            },
            404 if server.contains("mobile web") => {
                "桌面端未开启「移动端 Web 控制端点」，请在远程连接页打开后重试".to_string()
            }
            404 if server.contains("workspace not found") => "桌面端找不到该工作区".to_string(),
            404 => format!(
                "桌面端不支持该接口（HTTP 404），请升级桌面端的 remote-connect 扩展{}",
                translated_suffix(&server)
            ),
            400 | 405 | 413 | 426 => format!(
                "请求被桌面端拒绝（HTTP {status}）{}",
                translated_suffix(&server)
            ),
            429 => format!(
                "认证失败次数过多，请稍后重试（HTTP 429）{}",
                translated_suffix(&server)
            ),
            503 => format!(
                "桌面端并发连接已满，请稍后重试（HTTP 503）{}",
                translated_suffix(&server)
            ),
            s if s >= 500 => format!(
                "桌面端内部错误（HTTP {status}）{}",
                translated_suffix(&server)
            ),
            s => format!("桌面端返回 HTTP {s}{}", translated_suffix(&server)),
        };
        Self::Http { status, message }
    }

    /// 是否为「对端拒绝 / 不可达」一类可重试的网络错误（用于决定是否自动重连）。
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Connect { .. } | Self::Timeout | Self::Stream(_))
    }

    /// 是否表示缺少或填错了访问口令。
    pub fn is_auth_rejected(&self) -> bool {
        matches!(self, Self::Http { status: 401, .. })
    }
}

impl From<reqwest::Error> for MobileError {
    fn from(e: reqwest::Error) -> Self {
        if e.is_timeout() {
            Self::Timeout
        } else {
            Self::Connect {
                detail: describe(&e),
                source: e,
            }
        }
    }
}

impl From<serde_json::Error> for MobileError {
    fn from(e: serde_json::Error) -> Self {
        Self::Decode(e.to_string())
    }
}

impl From<std::io::Error> for MobileError {
    fn from(e: std::io::Error) -> Self {
        Self::Storage(e.to_string())
    }
}

/// 把 JSON 文本解析为 `T`；空响应体解析为 `T::default` 不可行时返回解码错误。
pub fn decode_json<T: DeserializeOwned>(text: &str) -> Result<T, MobileError> {
    serde_json::from_str(text).map_err(MobileError::from)
}

/// 统一映射桌面端 HTTP 403 / WS 拒绝帧里常见的英文原因。
fn match_server_reason(text: &str) -> Option<&'static str> {
    if text.contains("workspace sharing") {
        Some("桌面端已关闭工作区共享")
    } else if text.contains("workspace is not in shared workspace list") {
        Some("该工作区未加入桌面端共享列表")
    } else if text.contains("directory is outside shared workspaces") {
        Some("目标目录不在桌面端共享工作区范围内")
    } else if text.contains("session workspace is not shared") {
        Some("该会话所属工作区未共享")
    } else if text.contains("session has no shared workspace binding") {
        Some("该会话未绑定共享工作区，无法远程访问")
    } else if text.contains("session does not belong to requested workspace") {
        Some("该会话不属于当前请求的工作区")
    } else if text.contains("proxied loopback request requires auth_token") {
        Some("经反代转发的回环请求需要配置访问口令")
    } else if text.contains("proxied loopback request cannot verify tailscale whois") {
        Some("经反代转发的回环请求无法校验 Tailscale 身份，请改用「仅 Token」或直连 Tailscale 地址")
    } else if text.contains("remote PTY disabled") {
        Some("桌面端未开启远程终端（需同时启用工作区共享与远程写入）")
    } else if text.contains("remote PTY write disabled") {
        Some("桌面端已关闭远程终端写入权限")
    } else if text.contains("remote write operations are disabled") {
        Some("桌面端已关闭远程写入权限")
    } else if text.contains("workspace query param required") {
        Some("缺少工作区参数")
    } else if text.contains("invalid workspace path") {
        Some("工作区路径无效")
    } else if text.contains("workspace is not a directory") {
        Some("工作区路径不是目录")
    } else if text.contains("workspace not found") {
        Some("桌面端找不到该工作区")
    } else if text.contains("invalid session id") {
        Some("会话 ID 无效")
    } else if text.contains("too many concurrent connections") {
        Some("桌面端并发连接数已达上限")
    } else if text.contains("too many failed auth attempts") {
        Some("认证失败次数过多，请稍后重试")
    } else if text.contains("invalid session_id format") {
        Some("会话 ID 格式无效")
    } else if text.contains("too many concurrent hosted sessions") {
        Some("桌面端托管会话数已达上限（32）")
    } else {
        None
    }
}

/// 把桌面端 WS / 拒绝帧里的常见英文错误映射为中文提示；未匹配时记日志并返回截断原文。
pub fn translate_server_message(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "桌面端拒绝了请求".to_string();
    }
    if let Some(translated) = match_server_reason(trimmed) {
        return translated.to_string();
    }
    // 已经包含中文的消息直接透传。
    if trimmed
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
    {
        return trimmed.chars().take(200).collect();
    }
    log::warn!("未映射的桌面端英文错误：{trimmed}");
    trimmed.chars().take(200).collect()
}

fn translated_suffix(server: &str) -> String {
    let s = server.trim();
    if s.is_empty() {
        String::new()
    } else {
        format!("：{}", translate_server_message(s))
    }
}

/// 提取服务端 `{"error": "..."}` 文本；非 JSON 时退回截断后的原始正文。
fn server_error_text(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| body.trim().chars().take(200).collect())
}

/// 带原因链的错误描述（reqwest 的 `Display` 不含底层原因）。
fn describe(e: &reqwest::Error) -> String {
    let mut out = e.to_string();
    let mut cur = std::error::Error::source(e);
    while let Some(src) = cur {
        let text = src.to_string();
        if !text.is_empty() && !out.contains(&text) {
            out.push('：');
            out.push_str(&text);
        }
        cur = src.source();
    }
    out
}

#[cfg(test)]
#[path = "error_tests.rs"]
mod tests;
