//! 模拟 remote-connect Sidecar：用确定性的数据驱动移动端界面做端到端验证。
//!
//! 用法：`cargo run -p zhuye-mobile-core --example mock_sidecar [--port 4733] [--lan]`
//! 然后在移动端添加设备 `http://127.0.0.1:4733`（Android 真机可先 `adb reverse tcp:4733 tcp:4733`；
//! 局域网访问加 `--lan` 并改用电脑的局域网 IP）。
//!
//! 覆盖的路由与上游一致：`/status`、`/mobile/api/bootstrap`、`/mobile/api/live-sessions`、
//! `/v1/workspaces`、`/v1/sessions`、`/mobile/api/sessions/{id}/snapshot`、`/v1/fs/*`、`/v1/search`、
//! `/v1/git/*`，以及 WebSocket `/v1/ws/session` 与 `/v1/ws/pty`。不校验鉴权。
//!
//! 会话 `11111111-…`（前台会话）打开后自带三类挂起交互（工具审批、选择题、自由输入），
//! 用环境变量 `MOCK_PENDING=question` 之类的写法可以只保留其中几项；

mod data;
mod pty_ws;
mod session_ws;
mod util;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use util::{Prefixed, parse_query};

use data::{
    DIFF, PROJECT, bootstrap, fs_list, fs_read, fs_write, git_log, git_status, live_sessions,
    search, sessions, snapshot, status, workspaces,
};
use pty_ws::pty_ws;
use session_ws::session_ws;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let mut port = 4733u16;
    let mut lan = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => port = args.next().and_then(|v| v.parse().ok()).unwrap_or(port),
            "--lan" => lan = true,
            _ => {}
        }
    }
    let addr = if lan { "0.0.0.0" } else { "127.0.0.1" };
    let listener = TcpListener::bind((addr, port)).await.expect("bind");
    println!("mock sidecar listening on http://{addr}:{port}  (project = {PROJECT})");
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            break;
        };
        tokio::spawn(serve(stream));
    }
}

/// 先读出请求头与正文再分流；WebSocket 升级请求要原样重放给 tungstenite 完成握手。
async fn serve(stream: TcpStream) {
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
    if upgrade {
        let mut replay = head.into_bytes();
        replay.extend_from_slice(&body);
        let path = target.split('?').next().unwrap_or_default().to_owned();
        let query = parse_query(target.split_once('?').map(|(_, q)| q).unwrap_or_default());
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
        http_route(&mut reader, &method, &target, &body).await;
    }
}

async fn http_route(stream: &mut BufReader<TcpStream>, method: &str, target: &str, body: &[u8]) {
    let (route, query) = target.split_once('?').unwrap_or((target, ""));
    let query = parse_query(query);
    let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let (code, result): (u16, Value) = match (method, route) {
        ("GET", "/status") => (200, status()),
        ("GET", "/mobile/api/bootstrap") => (200, bootstrap()),
        ("GET", "/mobile/api/live-sessions") => (200, live_sessions()),
        ("GET", "/v1/workspaces") => (200, workspaces()),
        ("GET", "/v1/sessions") => (200, sessions(&query)),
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
    let payload = result.to_string();
    let head = format!(
        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    let _ = stream.get_mut().write_all(head.as_bytes()).await;
    let _ = stream.get_mut().write_all(payload.as_bytes()).await;
    let _ = stream.get_mut().shutdown().await;
}
