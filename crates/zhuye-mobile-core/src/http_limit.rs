//! HTTP 响应体流式限额读取：防止超大响应或恶意对端耗尽移动端内存。

use reqwest::Response;

use crate::error::MobileError;

/// 元信息与小 JSON 接口上限（`/status`、bootstrap、Git 状态/日志/写操作回执等）。
pub(crate) const MAX_META_BYTES: usize = 2 * 1024 * 1024;
/// 文件读取 JSON 响应上限（上游 `FILE_READ_MAX` 为 1 MiB，JSON 转义后留足余量）。
pub(crate) const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
/// 目录列表、搜索结果与会话列表响应上限。
pub(crate) const MAX_SEARCH_BYTES: usize = 4 * 1024 * 1024;
/// Git 工作树 diff 响应上限（上游 `diff_stat.rs` 原始上限 4 MiB 且会追加截断尾标，
/// 经 JSON 字符串转义后响应体可能超过 4 MiB，故留足 8 MiB 余量）。
pub(crate) const MAX_DIFF_BYTES: usize = 8 * 1024 * 1024;
/// 会话快照上限（长会话含多条记录与工具元信息）。
pub(crate) const MAX_SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;
/// 非 2xx 错误响应体读取上限（足够解析 `{"error": ...}`）。
pub(crate) const MAX_ERROR_BYTES: usize = 64 * 1024;

/// 按字节上限流式读取响应文本；`Content-Length` 或实际字节数超限时立即中止并返回错误。
pub(crate) async fn read_text_limited(
    mut resp: Response,
    max_bytes: usize,
) -> Result<String, MobileError> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        return Err(MobileError::ResponseTooLarge {
            limit_bytes: max_bytes,
        });
    }
    let initial = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map_or(0, |n| n.min(max_bytes).min(64 * 1024));
    let mut buf = Vec::with_capacity(initial);
    while let Some(chunk) = resp.chunk().await? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(MobileError::ResponseTooLarge {
                limit_bytes: max_bytes,
            });
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// 流式读取错误响应体，最多保留前 `max_bytes` 字节，避免非 2xx 大包撑爆内存。
pub(crate) async fn read_error_text(mut resp: Response, max_bytes: usize) -> String {
    let mut buf = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        let remaining = max_bytes.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        buf.extend_from_slice(&chunk[..take]);
        if buf.len() >= max_bytes {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(test)]
#[path = "http_limit_tests.rs"]
mod tests;
