//! 消息内容到可展示文本的转换（对齐 PWA `extractTextFromContent`）。

use serde_json::Value;

/// 从 `RolloutRecord::Message.content` / `ToolCallEndEvent.output` 提取可展示文本。
///
/// 新格式为序列化的 `Vec<ContentBlock>`（JSON 数组），旧格式为纯文本字符串；数组元素中的图片块
/// 以 `[图片]` 占位，其余无文本的块被跳过。
pub fn extract_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| match block {
                Value::String(s) => Some(s.clone()),
                Value::Object(map) => {
                    if let Some(text) = map.get("text").and_then(Value::as_str) {
                        return Some(text.to_string());
                    }
                    if let Some(diff) = map.get("unified_diff").and_then(Value::as_str) {
                        return Some(diff.to_string());
                    }
                    let is_image = map
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|t| t == "image");
                    is_image.then(|| "[图片]".to_string())
                }
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

const LEGACY_GOAL_DIRECT_WAKE: &str =
    "继续推进并执行当前目标（上一轮校验尚未达成目标，请基于事实状态继续完成改动与验证）。";
const LEGACY_GOAL_QUEUE_WAKE: &str = "继续推进当前目标(队列 goal 续跑)。";
const LEGACY_GOAL_PREFIX: &str = "[goal continuation] Continue working toward the active goal.";

/// 判断文本是否包含遗留的目标续跑唤醒标记（用于回放时折叠为系统提示）。
pub fn has_goal_continuation_marker(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed == LEGACY_GOAL_DIRECT_WAKE
        || trimmed == LEGACY_GOAL_QUEUE_WAKE
        || trimmed.starts_with(LEGACY_GOAL_PREFIX)
        || raw.contains(LEGACY_GOAL_PREFIX)
        || raw.contains(LEGACY_GOAL_DIRECT_WAKE)
        || raw.contains(LEGACY_GOAL_QUEUE_WAKE)
}

/// 剥离宿主注入的 `<system-reminder>...</system-reminder>`（含未闭合尾段）及纯目标续跑唤醒文案。
pub fn strip_injected_system_blocks(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(start) = lower.find("<system-reminder>") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let after_open = &lower[start + "<system-reminder>".len()..];
        if let Some(end_rel) = after_open.find("</system-reminder>") {
            let skip = start + "<system-reminder>".len() + end_rel + "</system-reminder>".len();
            rest = &rest[skip..];
        } else {
            // 修复原因/依据：未闭合尾段视为注入块截断，避免内部指令泄露到用户气泡。
            break;
        }
    }
    let cleaned = out.trim();
    if cleaned.is_empty()
        || cleaned == LEGACY_GOAL_DIRECT_WAKE
        || cleaned == LEGACY_GOAL_QUEUE_WAKE
        || cleaned.starts_with(LEGACY_GOAL_PREFIX)
    {
        String::new()
    } else {
        cleaned.to_string()
    }
}

/// 工具参数等结构化载荷的美化输出；字符串原样返回。
pub fn pretty_json(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
