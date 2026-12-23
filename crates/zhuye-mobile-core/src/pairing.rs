//! 配对输入解析：把桌面端二维码里的链接、裸 `host:port` 等统一归一为 [`PeerConfig`]。
//!
//! 桌面端「移动端 Web 控制端点」卡片里的二维码编码的是
//! `http(s)://<dns 或 IP>:<端口>/mobile[?token=…]`（上游 `remote_mobile_card.rs#derive_mobile_url`），
//! 原生端粘贴同一条链接即可完成配对；也接受裸地址手动输入。
//! 归一规则与上游 `p2p/probe.rs#normalize_manual_base_url` 保持一致。

use std::fmt;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::{DEFAULT_DAEMON_PORT, MobileError};

/// 一台已保存的桌面设备。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerConfig {
    pub id: String,
    /// 用户可见名称；缺省为主机名，可由用户改名。
    pub label: String,
    /// `http(s)://host[:port]`，无尾斜杠、无路径。
    pub base_url: String,
    /// 可选共享 Bearer Token（`token-only` / `same-user-plus-token` 模式需要）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_token: Option<String>,
    #[serde(default)]
    pub created_at_ms: u64,
}

impl fmt::Debug for PeerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeerConfig")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("base_url", &self.base_url)
            .field(
                "auth_token",
                &self.auth_token.as_ref().map(|_| "<redacted>"),
            )
            .field("created_at_ms", &self.created_at_ms)
            .finish()
    }
}

/// 解析配对输入得到的待保存设备。
#[derive(Clone, PartialEq, Eq)]
pub struct PairingDraft {
    pub base_url: String,
    pub auth_token: Option<String>,
    /// 建议显示名（主机名或 IP）。
    pub host_label: String,
}

impl fmt::Debug for PairingDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingDraft")
            .field("base_url", &self.base_url)
            .field(
                "auth_token",
                &self.auth_token.as_ref().map(|_| "<redacted>"),
            )
            .field("host_label", &self.host_label)
            .finish()
    }
}

/// 生成新的设备 id。
pub fn new_peer_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// 当前 unix 毫秒时间戳。
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 解析用户粘贴 / 输入的配对文本。
///
/// 接受三种形态：
/// - 桌面端二维码链接：`http(s)://host:port/mobile?token=…`（路径被忽略，`token` 被保留）；
/// - 带协议的任意地址：`https://host.tailnet.ts.net/`；
/// - 裸地址：`100.1.2.3`、`host:4732`、`[fd7a::1]:4732`、`fd7a::1`（均按 `http` 与默认端口 4732 补齐）。
pub fn parse_pairing_input(raw: &str) -> Result<PairingDraft, MobileError> {
    let trimmed = raw.trim().trim_matches(['<', '>', '"', '\'', '`', ' ']);
    if trimmed.is_empty() {
        return Err(MobileError::InvalidInput(
            "请输入桌面端的访问链接或 IP 地址".into(),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(MobileError::InvalidInput("地址包含非法控制字符".into()));
    }

    let with_scheme = if has_scheme_prefix(trimmed) {
        trimmed.to_string()
    } else if let Ok(v6) = trimmed.parse::<std::net::Ipv6Addr>() {
        format!("http://[{v6}]:{DEFAULT_DAEMON_PORT}")
    } else {
        format!("http://{trimmed}")
    };

    let parsed = Url::parse(&with_scheme).map_err(|_| {
        MobileError::InvalidInput(format!(
            "无效的桌面端地址：{}",
            crate::ws::redact_query_token(trimmed)
        ))
    })?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(MobileError::InvalidInput(format!(
            "不支持的协议 `{scheme}`，仅支持 http / https"
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(MobileError::InvalidInput("地址不能携带用户名或密码".into()));
    }
    // `Url::host_str` 对 IPv6 返回带方括号的形式，权限部分直接使用；显示名去掉括号。
    let host = parsed
        .host_str()
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .ok_or_else(|| MobileError::InvalidInput("地址缺少主机名或 IP".into()))?;
    let authority_host = host.trim_end_matches('.');
    let host_label = authority_host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();

    // `Url::port` 对显式写出的默认端口（`:80` / `:443`）也返回 None，需回看原始文本判断。
    let explicit_port = has_explicit_port(&with_scheme);
    let port = match parsed.port() {
        Some(p) => Some(p),
        // 未写端口：http 走 Sidecar 默认端口；https（tailscale serve / funnel）走标准端口。
        None if scheme == "http" && !explicit_port => Some(DEFAULT_DAEMON_PORT),
        None => None,
    };
    let authority = match port {
        Some(p) => format!("{authority_host}:{p}"),
        None => authority_host.to_string(),
    };

    // 跳过空值，取第一个非空 token（与上游 auth.rs 一致）。
    let auth_token = parsed
        .query_pairs()
        .filter(|(k, _)| k == "token")
        .map(|(_, v)| v.trim().to_string())
        .find(|t| !t.is_empty());

    Ok(PairingDraft {
        base_url: format!("{scheme}://{authority}"),
        auth_token,
        host_label,
    })
}

/// 判断开头是否为合法的 `scheme://` 前缀（避免裸地址 query 里含 `://` 时误判）。
fn has_scheme_prefix(text: &str) -> bool {
    let Some((scheme, _)) = text.split_once("://") else {
        return false;
    };
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// `scheme://` 之后、首个 `/ ? #` 之前的权限部分里是否出现了非空端口（IPv6 需越过 `]` 再找）。
fn has_explicit_port(with_scheme: &str) -> bool {
    let Some(rest) = with_scheme.split_once("://").map(|(_, r)| r) else {
        return false;
    };
    let authority: String = rest
        .chars()
        .take_while(|c| !matches!(c, '/' | '?' | '#'))
        .collect();
    let after_host = match authority.rfind(']') {
        Some(idx) => &authority[idx + 1..],
        None => &authority[..],
    };
    after_host
        .split_once(':')
        .is_some_and(|(_, port)| !port.is_empty())
}

/// 把 `http(s)://...` 转为 `ws(s)://...`（大小写不敏感）。
pub(crate) fn to_ws_base_url(base_url: &str) -> Option<String> {
    let rest = base_url.trim().trim_end_matches('/');
    let lower = rest.get(..8).map(str::to_ascii_lowercase);
    if lower.as_deref() == Some("https://") {
        return Some(format!("wss://{}", &rest[8..]));
    }
    let lower_http = rest.get(..7).map(str::to_ascii_lowercase);
    if lower_http.as_deref() == Some("http://") {
        return Some(format!("ws://{}", &rest[7..]));
    }
    None
}

impl PeerConfig {
    /// 由解析结果构造待保存设备；`label` 为空时使用主机名。
    pub fn from_draft(draft: &PairingDraft, label: Option<&str>) -> Self {
        let label = label
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .unwrap_or(&draft.host_label)
            .to_string();
        Self {
            id: new_peer_id(),
            label,
            base_url: draft.base_url.clone(),
            auth_token: draft
                .auth_token
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
            created_at_ms: now_ms(),
        }
    }

    /// 由解析结果与既有设备记录合并出待保存设备。
    ///
    /// - 同地址重复添加 / 重扫时沿用既有 `id` 与 `created_at_ms`；
    /// - 若新草稿带非空 `auth_token` 则更新为新口令；未带时若 `keep_existing_token`
    ///   为 `true` 则沿用既有口令（防止重扫桌面端默认不含 token 的二维码把口令清掉）；
    /// - 未填 `label` 时优先保留既有设备名称，避免覆盖用户自定义命名。
    pub fn merge_from_draft(
        existing: Option<&Self>,
        draft: &PairingDraft,
        explicit_label: Option<&str>,
        keep_existing_token: bool,
    ) -> Self {
        let trimmed_label = explicit_label.map(str::trim).filter(|l| !l.is_empty());
        let label = trimmed_label
            .or_else(|| {
                existing
                    .map(|p| p.label.as_str())
                    .filter(|l| !l.trim().is_empty())
            })
            .unwrap_or(&draft.host_label)
            .to_string();
        let draft_token = draft
            .auth_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned);
        let auth_token = match draft_token {
            Some(tok) => Some(tok),
            None if keep_existing_token => existing
                .and_then(|p| p.auth_token.as_deref())
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
            None => None,
        };
        Self {
            id: existing.map(|p| p.id.clone()).unwrap_or_else(new_peer_id),
            label,
            base_url: draft.base_url.clone(),
            auth_token,
            created_at_ms: existing.map(|p| p.created_at_ms).unwrap_or_else(now_ms),
        }
    }

    /// 从 `base_url` 提取主机名 / IP，用于设备详情展示。
    pub fn host_label(&self) -> String {
        Url::parse(&self.base_url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_string()))
            .unwrap_or_else(|| self.base_url.clone())
    }

    /// WebSocket 基地址：`http` → `ws`，`https` → `wss`。
    pub fn ws_base_url(&self) -> Option<String> {
        to_ws_base_url(&self.base_url)
    }

    /// 是否配置了非空口令。
    pub fn has_token(&self) -> bool {
        self.auth_token
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty())
    }
}

/// 配对地址的传输安全分级（M6）：仅提醒与二次确认，不改动 OS 明文开关（红线 #2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointSecurity {
    /// HTTPS（走 rustls + 内置根证书校验）。
    Https,
    /// Tailscale 网段（`100.64.0.0/10`、`fd7a:115c:a1e0::/48`、`*.ts.net`）或本机回环明文 HTTP。
    PlainTailnetOrLoopback,
    /// 局域网私有网段明文 HTTP（RFC1918 / ULA / `.local` / link-local）。
    PlainLan,
    /// 公网主机或未知域名明文 HTTP。
    PlainPublic,
}

impl EndpointSecurity {
    pub fn is_plain_public(self) -> bool {
        self == Self::PlainPublic
    }

    pub fn is_plain_non_tailnet(self) -> bool {
        matches!(self, Self::PlainLan | Self::PlainPublic)
    }
}

/// 按协议与主机范围分类 `base_url`。
pub fn classify_endpoint(base_url: &str) -> EndpointSecurity {
    let Ok(parsed) = Url::parse(base_url.trim()) else {
        return EndpointSecurity::PlainPublic;
    };
    if parsed.scheme().eq_ignore_ascii_case("https") {
        return EndpointSecurity::Https;
    }
    let Some(host) = parsed
        .host_str()
        .map(|h| h.trim_end_matches('.').trim_matches(['[', ']']))
        .filter(|h| !h.is_empty())
    else {
        return EndpointSecurity::PlainPublic;
    };
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") || lower.ends_with(".ts.net") {
        return EndpointSecurity::PlainTailnetOrLoopback;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => classify_ipv4(v4),
            std::net::IpAddr::V6(v6) => classify_ipv6(v6),
        };
    }
    if lower.ends_with(".local") || lower.ends_with(".lan") || lower.ends_with(".home.arpa") {
        return EndpointSecurity::PlainLan;
    }
    EndpointSecurity::PlainPublic
}

fn classify_ipv4(ip: std::net::Ipv4Addr) -> EndpointSecurity {
    let [a, b, _, _] = ip.octets();
    if ip.is_loopback() || (a == 100 && (64..=127).contains(&b)) {
        EndpointSecurity::PlainTailnetOrLoopback
    } else if ip.is_private() || ip.is_link_local() {
        EndpointSecurity::PlainLan
    } else {
        EndpointSecurity::PlainPublic
    }
}

fn classify_ipv6(ip: std::net::Ipv6Addr) -> EndpointSecurity {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return classify_ipv4(v4);
    }
    let segs = ip.segments();
    if ip.is_loopback() || (segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0) {
        EndpointSecurity::PlainTailnetOrLoopback
    } else if ip.is_unique_local() || ip.is_unicast_link_local() {
        EndpointSecurity::PlainLan
    } else {
        EndpointSecurity::PlainPublic
    }
}

#[cfg(test)]
#[path = "pairing_tests.rs"]
mod tests;
