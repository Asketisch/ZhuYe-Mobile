//! 系统返回键（Android 返回键 → escape）的分流决策测试。

use super::{BackAction, decide_back_action};

#[test]
fn open_keyboard_hides_first() {
    assert_eq!(decide_back_action(120.0, 3), BackAction::HideKeyboard);
    // 即使在根屏，也要先收键盘。
    assert_eq!(decide_back_action(1.0, 1), BackAction::HideKeyboard);
}

#[test]
fn deeper_stack_pops_navigation() {
    assert_eq!(decide_back_action(0.0, 2), BackAction::Pop);
    assert_eq!(decide_back_action(0.0, 9), BackAction::Pop);
}

#[test]
fn root_screen_goes_to_background() {
    assert_eq!(decide_back_action(0.0, 1), BackAction::Background);
    assert_eq!(decide_back_action(0.0, 0), BackAction::Background);
}
