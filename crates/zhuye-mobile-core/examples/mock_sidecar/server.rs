//! 可复用的模拟 Sidecar 服务实现（同时供 `mock_sidecar` 示例与 `tests/mock_e2e.rs` 使用）。

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::data::{
    DIFF, bootstrap, fs_list, fs_read, fs_write, git_log, git_status, live_sessions, search,
    sessions, snapshot, status, workspaces,
};
use crate::pty_ws::pty_ws;
use crate::session_ws::session_ws;
use crate::util::{Prefixed, parse_query};

/// 模拟服务端运行配置。
#[derive(Debug, Clone, Default)]
pub struct MockConfig {
    /// 可选访问口令；设置后 HTTP 与 WebSocket 均强制校验（缺失或错误返回 401）。
    pub token: Option<String>,
}

pub async fn serve_listener(listener: TcpListener, config: MockConfig) {
    let config = Arc::new(config);
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            break;
        };
        let cfg = Arc::clone(&config);
        tokio::spawn(serve(stream, cfg));
    }
}

fn tokens_match(expected: &str, provided: Option<&str>) -> bool {
    let Some(got) = provided else {
        return false;
    };
    let a = expected.as_bytes();
    let b = got.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn authorized(cfg: &MockConfig, bearer: Option<&str>, query: &HashMap<String, String>) -> bool {
    let Some(expected) = cfg.token.as_deref().filter(|t| !t.is_empty()) else {
        return true;
    };
    let provided = bearer
        .or_else(|| query.get("token").map(String::as_str))
        .map(str::trim)
        .filter(|t| !t.is_empty());
    tokens_match(expected, provided)
}

async fn write_json(stream: &mut BufReader<TcpStream>, code: u16, result: &Value) {
    let payload = result.to_string();
    let head = format!(
        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    let _ = stream.get_mut().write_all(head.as_bytes()).await;
    let _ = stream.get_mut().write_all(payload.as_bytes()).await;
    let _ = stream.get_mut().shutdown().await;
}

/// 先读出请求头与正文再分流；WebSocket 升级请求要原样重放给 tungstenite 完成握手。
async fn serve(stream: TcpStream, cfg: Arc<MockConfig>) {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    if reader.read_line(&mut head).await.unwrap_or(0) == 0 {
        return;
    }
    let mut request_line = head.split_whitespace();
    let method = request_line.next().unwrap_or_default().to_owned();
    let target = request_line.next().unwrap_or_default().to_owned();
    let mut upgrade = false;
    let mut length = 0usize;
    let mut bearer: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
            break;
        }
        // 空行是头部结束符，也要重放给 tungstenite。
        head.push_str(&line);
        if line.trim().is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if name == "upgrade" && value.eq_ignore_ascii_case("websocket") {
            upgrade = true;
        } else if name == "content-length" {
            length = value.parse().unwrap_or(0);
        } else if name == "authorization" {
            if let Some((scheme, tok)) = value.split_once(' ')
                && scheme.eq_ignore_ascii_case("bearer")
            {
                bearer = Some(tok.trim().to_owned());
            }
        }
    }
    const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
    if length > MAX_BODY_BYTES {
        return;
    }
    let mut body = vec![0u8; length];
    if reader.read_exact(&mut body).await.is_err() {
        return;
    }
    let (route, raw_query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let query = parse_query(raw_query);
    if !authorized(&cfg, bearer.as_deref(), &query) {
        eprintln!("{method} {route} -> 401");
        write_json(
            &mut reader,
            401,
            &json!({"error": "missing or invalid bearer token"}),
        )
        .await;
        return;
    }
    if upgrade {
        let mut replay = head.into_bytes();
        replay.extend_from_slice(&body);
        let path = route.to_owned();
        let Ok(ws) = tokio_tungstenite::accept_async(Prefixed::new(reader, replay)).await else {
            return;
        };
        eprintln!("WS {path}");
        if path == "/v1/ws/pty" {
            pty_ws(ws).await;
        } else {
            session_ws(ws, query).await;
        }
    } else {
        http_route(&mut reader, &cfg, &method, route, &query, &body).await;
    }
}

async fn http_route(
    stream: &mut BufReader<TcpStream>,
    cfg: &MockConfig,
    method: &str,
    route: &str,
    query: &HashMap<String, String>,
    body: &[u8],
) {
    let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let auth_required = cfg.token.as_deref().is_some_and(|t| !t.is_empty());
    let (code, result): (u16, Value) = match (method, route) {
        ("GET", "/status") => (200, status()),
        ("GET", "/mobile/api/bootstrap") => (200, bootstrap(auth_required)),
        ("GET", "/mobile/api/live-sessions") => (200, live_sessions()),
        ("GET", "/v1/workspaces") => (200, workspaces()),
        ("GET", "/v1/sessions") => (200, sessions(query)),
        ("GET", path)
            if path.starts_with("/mobile/api/sessions/") && path.ends_with("/snapshot") =>
        {
            let id = path
                .strip_prefix("/mobile/api/sessions/")
                .unwrap_or_default();
            (200, snapshot(id.strip_suffix("/snapshot").unwrap_or(id)))
        }
        ("POST", "/v1/fs/list") => (200, fs_list(&body)),
        ("POST", "/v1/fs/read") => (200, fs_read(&body)),
        ("POST", "/v1/fs/write") => (200, fs_write(&body)),
        ("POST", "/v1/search") => (200, search(&body)),
        ("POST", "/v1/git/status") => (200, git_status()),
        ("POST", "/v1/git/log") => (200, git_log()),
        ("POST", "/v1/git/working-diff") => (200, json!(DIFF)),
        ("POST", "/v1/git/stage") | ("POST", "/v1/git/unstage") => (200, json!({"ok": true})),
        ("POST", "/v1/git/commit") => (200, json!("mock: 已提交")),
        _ => (404, json!({"error": "not found"})),
    };
    // 请求日志：端到端验证时据此确认客户端发出的方法与路径。
    eprintln!("{method} {route} -> {code}");
    write_json(stream, code, &result).await;
}
