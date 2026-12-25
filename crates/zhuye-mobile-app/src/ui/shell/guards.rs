//! 导航返回拦截：保护文件页未保存更改与保存中状态（M5）。

use gpui::{Context, ParentElement, Window};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    WindowExt as _,
    dialog::{DialogClose, DialogFooter},
};

use super::AppShell;
use super::screen::Screen;
use crate::state::ToastLevel;

/// 文件页返回动作的分流决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileBackAction {
    Allow,
    BlockSaving,
    ConfirmDiscard,
}

pub(super) fn decide_file_back(saving: bool, dirty: bool) -> FileBackAction {
    if saving {
        FileBackAction::BlockSaving
    } else if dirty {
        FileBackAction::ConfirmDiscard
    } else {
        FileBackAction::Allow
    }
}

impl AppShell {
    /// 解析外部深链；合法则打开添加设备页，格式非法时弹出错误轻提示（日志不打印原文以免泄露口令）。
    pub(super) fn handle_raw_deep_link(
        &mut self,
        raw: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match crate::platform::parse_deep_link(raw) {
            Some(prefill) => self.open_deep_link(prefill, false, window, cx),
            None => {
                log::warn!("忽略格式无效的深链");
                if let Some(app) = &self.app {
                    app.update(cx, |app, cx| {
                        app.toast(ToastLevel::Error, "无法识别该配对深链，请检查链接格式", cx)
                    });
                }
            }
        }
    }

    /// 统一拦截顶栏返回与系统返回键：文件页保存中阻止退出，有未保存更改时弹窗确认。
    pub(super) fn request_pop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let file_state = match self.stack.last() {
            Some((Screen::File(file), _)) => Some(file.read(cx).save_state()),
            _ => None,
        };
        if let Some((saving, dirty)) = file_state {
            match decide_file_back(saving, dirty) {
                FileBackAction::Allow => self.pop(window, cx),
                FileBackAction::BlockSaving => {
                    if let Some(app) = &self.app {
                        app.update(cx, |app, cx| {
                            app.toast(ToastLevel::Info, "正在保存，请稍候…", cx)
                        });
                    }
                }
                FileBackAction::ConfirmDiscard => {
                    let shell = cx.weak_entity();
                    window.open_dialog(cx, move |dialog, _, _| {
                        let shell = shell.clone();
                        dialog
                            .title("放弃未保存的更改？")
                            .child("当前文件还有未保存的修改，离开后将丢失这些改动。")
                            .footer(
                                DialogFooter::new()
                                    .child(
                                        DialogClose::new().child(
                                            Button::new("file-leave-cancel").label("继续编辑"),
                                        ),
                                    )
                                    .child(
                                        Button::new("file-leave-ok")
                                            .danger()
                                            .label("放弃离开")
                                            .on_click(move |_, window, cx| {
                                                let _ = shell
                                                    .update(cx, |shell, cx| shell.pop(window, cx));
                                                window.close_dialog(cx);
                                            }),
                                    ),
                            )
                    });
                }
            }
            return;
        }
        self.pop(window, cx);
    }
}

#[cfg(test)]
mod tests {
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
}
