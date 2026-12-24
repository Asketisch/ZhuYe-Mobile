//! 模拟 remote-connect Sidecar：用确定性的数据驱动移动端界面做端到端验证。
//!
//! 用法：`cargo run -p zhuye-mobile-core --example mock_sidecar [--port 4733] [--lan] [--token <口令>]`
//! 然后在移动端添加设备 `http://127.0.0.1:4733`（Android 真机可先 `adb reverse tcp:4733 tcp:4733`；
//! 局域网访问加 `--lan` 并改用电脑的局域网 IP；模拟真实扩展的回环口令校验可加 `--token <口令>`）。
//!
//! 覆盖的路由与上游一致：`/status`、`/mobile/api/bootstrap`、`/mobile/api/live-sessions`、
//! `/v1/workspaces`、`/v1/sessions`、`/mobile/api/sessions/{id}/snapshot`、`/v1/fs/*`、`/v1/search`、
//! `/v1/git/*`，以及 WebSocket `/v1/ws/session` 与 `/v1/ws/pty`。
//!
//! 会话 `11111111-…`（前台会话）打开后自带三类挂起交互（工具审批、选择题、自由输入），
//! 用环境变量 `MOCK_PENDING=question` 之类的写法可以只保留其中几项。

mod data;
mod pty_ws;
mod server;
mod session_ws;
mod util;

use tokio::net::TcpListener;

use data::PROJECT;
use server::{MockConfig, serve_listener};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let mut port = 4733u16;
    let mut lan = false;
    let mut token: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => port = args.next().and_then(|v| v.parse().ok()).unwrap_or(port),
            "--lan" => lan = true,
            "--token" => {
                token = args
                    .next()
                    .map(|v| v.trim().to_owned())
                    .filter(|v| !v.is_empty());
            }
            _ => {}
        }
    }
    let addr = if lan { "0.0.0.0" } else { "127.0.0.1" };
    let listener = TcpListener::bind((addr, port)).await.expect("bind");
    let bound = listener.local_addr().expect("local_addr");
    let auth_hint = if token.is_some() {
        "auth = token"
    } else {
        "auth = none"
    };
    println!("mock sidecar listening on http://{bound}  (project = {PROJECT}, {auth_hint})");
    serve_listener(listener, MockConfig { token }).await;
}
