//! `reducer::text` 文本提取与 JSON 美化单元测试。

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
