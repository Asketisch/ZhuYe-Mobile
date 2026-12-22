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

/// 工具参数等结构化载荷的美化输出；字符串原样返回。
pub fn pretty_json(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::{extract_text, pretty_json};
    use serde_json::{Value, json};

    #[test]
    fn extracts_text_from_string_array_and_image() {
        assert_eq!(extract_text(&json!("hi")), "hi");
        assert_eq!(
            extract_text(
                &json!(["第一段", {"type": "text", "text": "第二段"}, {"type": "image", "data": "…"}, ""])
            ),
            "第一段\n第二段\n[图片]"
        );
        assert_eq!(extract_text(&Value::Null), "");
        assert_eq!(extract_text(&json!({"a": 1})), "{\n  \"a\": 1\n}");
    }

    #[test]
    fn pretty_json_keeps_strings_verbatim() {
        assert_eq!(pretty_json(&json!("cmd")), "cmd");
        assert_eq!(
            pretty_json(&json!({"cmd": "ls"})),
            "{\n  \"cmd\": \"ls\"\n}"
        );
        assert_eq!(pretty_json(&Value::Null), "");
    }
}
