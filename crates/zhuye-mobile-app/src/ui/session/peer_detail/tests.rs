//! 历史会话分页的纯逻辑判断。

use super::sessions::is_remote_readonly;
use super::{history_has_more, history_has_more_after_page};

#[test]
fn full_batch_implies_more_pages() {
    assert!(history_has_more(50));
    assert!(!history_has_more(49));
    assert!(!history_has_more(0));
}

#[test]
fn pagination_stops_when_full_page_adds_no_new_ids() {
    assert!(history_has_more_after_page(50, 1));
    assert!(!history_has_more_after_page(50, 0));
    assert!(!history_has_more_after_page(49, 49));
}

#[test]
fn only_remote_slot_marks_session_non_streaming_readonly() {
    assert!(is_remote_readonly("remote"));
    assert!(!is_remote_readonly("foreground"));
    assert!(!is_remote_readonly("background"));
    assert!(!is_remote_readonly("hosted"));
}
