//! `WsPtyFrame` 线格式契约测试。

use super::WsPtyFrame;

#[test]
fn wire_tags_match_upstream() {
    let f: WsPtyFrame = serde_json::from_str(r#"{"type":"input","data_b64":"aGk="}"#).unwrap();
    assert_eq!(WsPtyFrame::input_bytes(b"hi"), f);
    let out: WsPtyFrame =
        serde_json::from_str(r#"{"type":"output","data_b64":"5L2g5aW9"}"#).unwrap();
    assert_eq!(out.output_bytes().as_deref(), Some("你好".as_bytes()));
    let exit: WsPtyFrame = serde_json::from_str(r#"{"type":"exit","code":null}"#).unwrap();
    assert_eq!(exit, WsPtyFrame::Exit { code: None });
}
