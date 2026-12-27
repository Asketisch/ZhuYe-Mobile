//! `ws::util` 单元测试：增量 UTF-8 解码与口令脱敏。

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

#[test]
fn invalid_byte_does_not_stall_following_output() {
    let mut dec = IncrementalUtf8::default();
    assert_eq!(dec.push(&[0xff, b'o', b'k']), "\u{FFFD}ok");
    assert_eq!(dec.push("你好".as_bytes()), "你好");
    assert_eq!(dec.flush(), "");
}

#[test]
fn redacts_query_tokens_in_error_text() {
    let raw = "url error: ws://host:4732/v1/ws/session?workspace=%2Fa&token=secret123&live=1";
    let got = super::redact_query_token(raw);
    assert!(!got.contains("secret123"), "{got}");
    assert!(got.contains("token=<redacted>&live=1"), "{got}");
}

#[test]
fn redacts_case_insensitive_tokens_delimiters_and_bearer() {
    let raw = "TOKEN=sec1,ToKeN=sec2;token=sec3}\nAuthorization: Bearer jwt.abc-123\r\nbearer   tok_xyz\t错误";
    let got = super::redact_query_token(raw);
    assert_eq!(
        got,
        "TOKEN=<redacted>,ToKeN=<redacted>;token=<redacted>}\nAuthorization: Bearer <redacted>\r\nbearer   <redacted>\t错误"
    );
    // 非单词边界的 `nonbearer` 不应误脱敏；末尾空 `Bearer ` 保持原样。
    assert_eq!(
        super::redact_query_token("nonbearer plain Bearer "),
        "nonbearer plain Bearer "
    );
    // 多字节中文字符紧邻分隔符时不发生切片越界。
    let utf8 = "错误：TOKEN=abc,继续";
    assert_eq!(
        super::redact_query_token(utf8),
        "错误：TOKEN=<redacted>,继续"
    );
}
