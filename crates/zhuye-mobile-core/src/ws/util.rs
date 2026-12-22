//! WS 公共工具：错误归类与增量 UTF-8 解码。

use tokio_tungstenite::tungstenite::error::Error as WsError;

use crate::error::MobileError;

/// 把 tungstenite 错误归并为中文提示；HTTP 握手被拒（401 / 403）沿用状态码归类。
pub(crate) fn describe_ws_error(e: WsError) -> String {
    match &e {
        WsError::Http(resp) => MobileError::from_http(resp.status().as_u16(), "").to_string(),
        WsError::Io(io) => format!("连接中断：{io}"),
        WsError::ConnectionClosed | WsError::AlreadyClosed => "连接已关闭".to_string(),
        other => format!("会话流错误：{other}"),
    }
}

/// 分块字节流的增量 UTF-8 解码：多字节字符跨块到达时不产生乱码。
#[derive(Debug, Default)]
pub(crate) struct IncrementalUtf8 {
    pending: Vec<u8>,
}

impl IncrementalUtf8 {
    /// 送入一块字节，返回其中已能完整解码的文本；不完整的尾部留待下一块。
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        match String::from_utf8(std::mem::take(&mut self.pending)) {
            Ok(s) => s,
            Err(e) => {
                let valid_up_to = e.utf8_error().valid_up_to();
                let mut buf = e.into_bytes();
                self.pending = buf.split_off(valid_up_to);
                String::from_utf8(buf).unwrap_or_default()
            }
        }
    }

    /// 通道结束时清空残留字节（按有损解码输出）。
    pub fn flush(&mut self) -> String {
        String::from_utf8_lossy(&std::mem::take(&mut self.pending)).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::IncrementalUtf8;

    #[test]
    fn joins_multibyte_characters_split_across_chunks() {
        let mut dec = IncrementalUtf8::default();
        let bytes = "a你b".as_bytes();
        assert_eq!(dec.push(&bytes[..2]), "a"); // 「你」只到了第 1 个字节
        assert_eq!(dec.push(&bytes[2..4]), "你"); // 补齐后整体解码
        assert_eq!(dec.push(&bytes[4..]), "b");
        assert_eq!(dec.flush(), "");
    }

    #[test]
    fn incomplete_tail_is_lossy_on_flush() {
        let mut dec = IncrementalUtf8::default();
        assert_eq!(dec.push(&[0xe4, 0xb8]), "");
        assert_eq!(dec.flush(), "\u{FFFD}");
    }
}
