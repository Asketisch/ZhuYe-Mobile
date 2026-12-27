//! `/v1/ws/pty` 双向帧（上游 `remote-host/src/p2p/pty_client.rs#WsPtyFrame`）。
//!
//! 该枚举定义在 Sidecar 的二进制 crate 内、未随 `remote-ipc` 导出，故在此镜像；`type` 标签为
//! snake_case，`data_b64` 为标准 Base64。

use serde::{Deserialize, Serialize};

/// 下行（`output` / `exit` / `error`）与上行（`input` / `resize`）PTY 控制帧。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsPtyFrame {
    Input { data_b64: String },
    Resize { cols: u16, rows: u16 },
    Output { data_b64: String },
    Exit { code: Option<i32> },
    Error { msg: String },
}

impl WsPtyFrame {
    /// 构造携带原始字节的输入帧。
    pub fn input_bytes(bytes: &[u8]) -> Self {
        use base64::Engine as _;
        Self::Input {
            data_b64: base64::engine::general_purpose::STANDARD.encode(bytes),
        }
    }

    /// 解码 `output` 帧的字节内容；非 `output` 帧返回 `None`。
    pub fn output_bytes(&self) -> Option<Vec<u8>> {
        use base64::Engine as _;
        match self {
            Self::Output { data_b64 } => base64::engine::general_purpose::STANDARD
                .decode(data_b64)
                .ok(),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "pty_tests.rs"]
mod tests;
