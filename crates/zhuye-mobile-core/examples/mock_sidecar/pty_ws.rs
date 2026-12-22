//! 模拟 Sidecar 的终端 WebSocket：一个只会几条命令的假 shell。
//!
//! 逐行回显输入并执行 `ls` / `git status` / `vim` / `clear`；`vim` 演示备用屏幕、反显与光标定位，
//! 在其中按 `q` 退出。转义序列（方向键等）整体吞掉不回显，但会记进日志，端到端验证时据此核对按键编码。

use base64::Engine as _;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::util::Ws;

pub(crate) async fn pty_ws(mut ws: Ws) {
    let output = |text: &str| {
        Message::Text(
            json!({"type": "output", "data_b64": base64::engine::general_purpose::STANDARD.encode(text.as_bytes())})
                .to_string()
                .into(),
        )
    };
    if ws.send(output(BANNER)).await.is_err() {
        return;
    }
    let mut shell = MockShell::default();
    while let Some(Ok(msg)) = ws.next().await {
        let Message::Text(text) = msg else {
            continue;
        };
        let Ok(frame) = serde_json::from_str::<Value>(text.as_str()) else {
            continue;
        };
        eprintln!("WS pty <- {}", frame["type"].as_str().unwrap_or("?"));
        let out = match frame["type"].as_str() {
            Some("resize") => shell.resize(),
            Some("input") => {
                let Some(raw) = frame["data_b64"]
                    .as_str()
                    .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
                else {
                    continue;
                };
                if raw.iter().any(|b| (0..0x20).contains(b) && *b != b'\r') {
                    eprintln!("WS pty input {:?}", String::from_utf8_lossy(&raw));
                }
                shell.input(&raw)
            }
            _ => continue,
        };
        if ws.send(output(&out)).await.is_err() {
            break;
        }
    }
    let _ = ws
        .send(Message::Text(
            json!({"type": "exit", "code": 0}).to_string().into(),
        ))
        .await;
}

const BANNER: &str =
    "Mock shell (zhuye-mobile e2e)。输入命令后回车：ls / git status / vim / clear\r\n\r\n$ ";

/// 假 shell 的状态：当前输入行，以及是否处在全屏应用里。
#[derive(Default)]
struct MockShell {
    line: Vec<u8>,
    full_screen: bool,
}

impl MockShell {
    /// 尺寸变化：真实终端只会给 shell 发 `SIGWINCH`，这里简单一点，重画当前画面。
    fn resize(&mut self) -> String {
        self.line.clear();
        if self.full_screen {
            FULL_SCREEN.to_owned()
        } else {
            format!("\x1b[2J\x1b[H{BANNER}")
        }
    }

    fn input(&mut self, raw: &[u8]) -> String {
        let mut out = String::new();
        let mut i = 0;
        while let Some(&byte) = raw.get(i) {
            i += 1;
            match byte {
                // 转义序列整体吞掉：`ESC [ …` / `ESC O …` 共 3 字节，单独的 ESC 1 字节。
                0x1b => {
                    if matches!(raw.get(i), Some(b'[' | b'O')) {
                        i += 2;
                    }
                }
                b'\r' | b'\n' if self.full_screen => self.line.clear(),
                b'\r' | b'\n' => {
                    let cmd = String::from_utf8_lossy(&self.line).trim().to_owned();
                    self.line.clear();
                    self.full_screen = matches!(cmd.as_str(), "vim" | "top");
                    out.push_str(&command_output(&cmd, self.full_screen));
                }
                0x03 => {
                    self.line.clear();
                    if !self.full_screen {
                        out.push_str("^C\r\n$ ");
                    }
                }
                0x04 => out.push_str("\r\nlogout\r\n"),
                0x7f => {
                    if self.line.pop().is_some() {
                        out.push_str("\x08 \x08");
                    }
                }
                0x20..=0x7e if self.full_screen => {
                    // 全屏应用里只有 `q` 有意义：退出并回到原来的屏幕。
                    if byte == b'q' {
                        self.full_screen = false;
                        out.push_str("\x1b[?1049l\r\n$ ");
                    }
                }
                0x20..=0x7e => {
                    self.line.push(byte);
                    out.push(byte as char);
                }
                _ => {}
            }
        }
        out
    }
}

/// 全屏应用的一帧：边框宽度按单元格算（中文与全角标点各占 2 格），内文 26 格 + 首尾空格 + 4 个补齐 = 32 格。
const FULL_SCREEN: &str = "\x1b[?1049h\x1b[H┌──────────────────────────────┐\r\n│ \x1b[7m mock 全屏应用：按 q 退出\x1b[0m    │\r\n└──────────────────────────────┘\r\n\x1b[5;10H光标定位到第 5 行第 10 列";

fn command_output(cmd: &str, full_screen: bool) -> String {
    let mut out = String::from("\r\n");
    match cmd {
        "" => {}
        "clear" => out.push_str("\x1b[2J\x1b[H"),
        "ls" | "ls -la" => out.push_str(
            "\x1b[1;34mdocs\x1b[0m  \x1b[1;32mREADME.md\x1b[0m  \x1b[1;34msrc\x1b[0m  Cargo.toml  notes.txt\r\n中文文件名：\x1b[3m指南.md\x1b[0m  \x1b[41;97m冲突副本.txt\x1b[0m\r\n",
        ),
        "git status" => out.push_str("On branch \x1b[32mfeat/mobile-client\x1b[0m\r\nChanges not staged for commit:\r\n  \x1b[31mmodified:   src/auth.rs\x1b[0m\r\n  \x1b[31mdeleted:    old_module.rs\x1b[0m\r\nUntracked files:\r\n  \x1b[31mnotes.txt\x1b[0m\r\n"),
        "vim" | "top" => out.push_str(FULL_SCREEN),
        _ => out.push_str(&format!("bash: {cmd}: command not found\r\n")),
    }
    // 全屏应用自己接管画面，不打印提示符。
    if !full_screen {
        out.push_str("$ ");
    }
    out
}
