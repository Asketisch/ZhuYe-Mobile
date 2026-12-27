//! WS 公共工具：错误归类与增量 UTF-8 解码。

use tokio_tungstenite::tungstenite::error::Error as WsError;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::error::MobileError;

/// 会话流单条消息上限 8 MiB、单帧上限 4 MiB（留足大工具输出余量，远低于默认 64 MiB）。
pub(crate) const SESSION_WS_MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const SESSION_WS_MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
/// 终端流单条消息上限 1 MiB、单帧上限 512 KiB（对齐 `MAX_BACKLOG_BYTES`）。
pub(crate) const PTY_WS_MAX_MESSAGE_BYTES: usize = 1024 * 1024;
pub(crate) const PTY_WS_MAX_FRAME_BYTES: usize = 512 * 1024;

/// 构造收紧单帧 / 单消息字节上限的 WebSocket 配置，防止异常对端拉爆内存。
pub(crate) fn ws_config(max_message_bytes: usize, max_frame_bytes: usize) -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(max_message_bytes))
        .max_frame_size(Some(max_frame_bytes))
}

/// 把 tungstenite 错误归并为中文提示；HTTP 握手被拒（401 / 403 / 404 / 426）沿用状态码与响应体归类。
pub(crate) fn describe_ws_error(e: WsError) -> String {
    describe_ws_error_with_status(&e).1
}

/// 同 [`describe_ws_error`]，同时返回 HTTP 握手状态码（若有），供会话流判断错误是否可重试。
pub(crate) fn describe_ws_error_with_status(e: &WsError) -> (Option<u16>, String) {
    match e {
        WsError::Http(resp) => {
            let status = resp.status().as_u16();
            let body = resp
                .body()
                .as_deref()
                .map(|bytes| String::from_utf8_lossy(bytes))
                .unwrap_or_default();
            (
                Some(status),
                MobileError::from_http(status, &body).to_string(),
            )
        }
        WsError::Io(io) => (None, format!("连接中断：{io}")),
        WsError::ConnectionClosed | WsError::AlreadyClosed => (None, "连接已关闭".to_string()),
        other => (
            None,
            format!("会话流错误：{}", redact_query_token(&other.to_string())),
        ),
    }
}

/// 对可能出现在错误消息、响应头或 URL 里的 `token=<secret>` 与 `Bearer <secret>` 做脱敏（ASCII 大小写不敏感）。
pub(crate) fn redact_query_token(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut chunk_start = 0;
    let is_delim = |b: u8| {
        matches!(
            b,
            b'&' | b'#'
                | b' '
                | b'\t'
                | b'\r'
                | b'\n'
                | b'"'
                | b'\''
                | b')'
                | b']'
                | b','
                | b';'
                | b'}'
        )
    };
    while i < bytes.len() {
        if bytes.len() - i >= 6 && bytes[i..i + 6].eq_ignore_ascii_case(b"token=") {
            let value_start = i + 6;
            let mut end = value_start;
            while end < bytes.len() && !is_delim(bytes[end]) {
                end += 1;
            }
            out.push_str(&text[chunk_start..value_start]);
            out.push_str("<redacted>");
            i = end;
            chunk_start = end;
            continue;
        }
        if (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && bytes.len() - i >= 7
            && bytes[i..i + 6].eq_ignore_ascii_case(b"bearer")
            && matches!(bytes[i + 6], b' ' | b'\t')
        {
            let mut value_start = i + 6;
            while value_start < bytes.len() && matches!(bytes[value_start], b' ' | b'\t') {
                value_start += 1;
            }
            let mut end = value_start;
            while end < bytes.len() && !is_delim(bytes[end]) {
                end += 1;
            }
            if end > value_start {
                out.push_str(&text[chunk_start..value_start]);
                out.push_str("<redacted>");
                i = end;
                chunk_start = end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[chunk_start..]);
    out
}

/// 桌面端会话流打开阶段失败的错误码（上游 `ws_bridge.rs`）。
pub(crate) const OPEN_FAILED_CODE: &str = "tailscale_ws_open_failed";

/// 解析首帧打开阶段拒绝（`tailscale_ws_open_failed` 错误事件或 `{"error": …}`），返回 `(code, 中文提示)`。
pub(crate) fn parse_open_rejection(txt: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(txt).ok()?;
    let msg = v.get("msg");
    if msg
        .and_then(|m| m.get("type"))
        .and_then(serde_json::Value::as_str)
        == Some("error")
        && msg
            .and_then(|m| m.get("code"))
            .and_then(serde_json::Value::as_str)
            == Some(OPEN_FAILED_CODE)
    {
        let raw = msg
            .and_then(|m| m.get("message"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        return Some((
            OPEN_FAILED_CODE.into(),
            crate::error::translate_server_message(raw),
        ));
    }
    let error = v.get("error").and_then(serde_json::Value::as_str)?;
    Some((
        "open_rejected".into(),
        crate::error::translate_server_message(error),
    ))
}

/// 分块字节流的增量 UTF-8 解码：多字节字符跨块到达时不产生乱码，非法字节用替换符跳过不阻塞。
#[derive(Debug, Default)]
pub(crate) struct IncrementalUtf8 {
    pending: Vec<u8>,
}

impl IncrementalUtf8 {
    /// 送入一块字节，返回其中已能完整解码的文本；不完整的尾部留待下一块。
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut buf = std::mem::take(&mut self.pending);
        let mut out = String::new();
        let mut start = 0;
        while start < buf.len() {
            match std::str::from_utf8(&buf[start..]) {
                Ok(valid) => {
                    out.push_str(valid);
                    start = buf.len();
                }
                Err(e) => {
                    let valid_up_to = e.valid_up_to();
                    if valid_up_to > 0 {
                        out.push_str(
                            std::str::from_utf8(&buf[start..start + valid_up_to])
                                .unwrap_or_default(),
                        );
                    }
                    start += valid_up_to;
                    if let Some(len) = e.error_len() {
                        // 确定的非法字节：输出替换符并前进，避免阻塞后续全部终端输出。
                        out.push('\u{FFFD}');
                        start += len;
                    } else {
                        // 尾部是不完整的多字节前缀：留待下一块拼齐。
                        self.pending = buf.split_off(start);
                        break;
                    }
                }
            }
        }
        out
    }

    /// 通道结束时清空残留字节（按有损解码输出）。
    pub fn flush(&mut self) -> String {
        String::from_utf8_lossy(&std::mem::take(&mut self.pending)).into_owned()
    }
}

#[cfg(test)]
#[path = "util_tests.rs"]
mod tests;
