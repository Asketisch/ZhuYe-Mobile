//! 历史会话分页的纯逻辑判断。

use super::history_has_more;

#[test]
fn full_batch_implies_more_pages() {
    assert!(history_has_more(50));
    assert!(!history_has_more(49));
    assert!(!history_has_more(0));
}
