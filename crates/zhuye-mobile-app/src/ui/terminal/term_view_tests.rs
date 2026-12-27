//! `term_view` 控制字符过滤纯函数单元测试。

use super::sanitize_term_notice;

#[test]
fn sanitize_term_notice_strips_escape_and_control_chars() {
    // ESC 转义序列与响铃/退格/C1 CSI 均应被移除，换行/回车/制表规整为空格。
    let raw = "错误\x1b[31m红字\x07\x08\x7f\u{9b}2J\r\n第二行\t内容";
    assert_eq!(sanitize_term_notice(raw), "错误[31m红字2J  第二行 内容");
    assert_eq!(
        sanitize_term_notice("正常中文提示：超时"),
        "正常中文提示：超时"
    );
}
