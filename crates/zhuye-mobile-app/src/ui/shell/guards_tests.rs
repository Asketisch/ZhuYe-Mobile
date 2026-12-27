//! `shell::guards` 文件页返回拦截单元测试。

use super::{FileBackAction, decide_file_back};

#[test]
fn saving_blocks_navigation_even_when_dirty() {
    assert_eq!(decide_file_back(true, false), FileBackAction::BlockSaving);
    assert_eq!(decide_file_back(true, true), FileBackAction::BlockSaving);
}

#[test]
fn dirty_file_prompts_before_leaving() {
    assert_eq!(
        decide_file_back(false, true),
        FileBackAction::ConfirmDiscard
    );
}

#[test]
fn clean_file_allows_pop() {
    assert_eq!(decide_file_back(false, false), FileBackAction::Allow);
}
