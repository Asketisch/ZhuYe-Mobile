//! 文件预览与编辑：`POST /v1/fs/read` 读取；可写且是完整的文本文件时允许编辑并 `POST /v1/fs/write` 保存。
//!
//! 预览与编辑共用同一个虚拟化的代码编辑器组件（只读 ↔ 可写），大文件不会整段参与布局。
//! 二进制文件与被桌面端截断的文件只读，避免把残缺内容写回去。

use std::sync::Arc;

use gpui::{
    AnyElement, AnyWindowHandle, Context, Entity, EventEmitter, Subscription, Window, div,
    prelude::*,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    ActiveTheme, Disableable, IconName, Sizable, StyledExt,
    input::{Editor, EditorState, InputEvent},
};
use zhuye_mobile_core::protocol::FileContent;

use crate::platform;
use crate::state::{AppState, Nav, ToastLevel, spawn_io};
use crate::ui::{error_box, human_size, loading_row, pill};

pub struct FileView {
    app: Entity<AppState>,
    peer_id: String,
    workspace: String,
    path: String,
    window: AnyWindowHandle,
    editor: Entity<EditorState>,
    content: Option<FileContent>,
    editing: bool,
    dirty: bool,
    loading: bool,
    saving: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl FileView {
    pub fn new(
        app: Entity<AppState>,
        peer_id: &str,
        workspace: &str,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx).line_number(true);
            state.set_readonly(true, cx);
            state
        });
        let subscription = cx.subscribe_in(&editor, window, |this, _, ev, window, cx| {
            this.on_editor_event(ev, window, cx)
        });
        let observe_app = cx.observe(&app, |this, app, cx| {
            if !app.read(cx).can_write(&this.peer_id) && this.editing && !this.saving {
                this.cancel_editing(cx);
            }
            cx.notify();
        });
        let mut this = Self {
            app,
            peer_id: peer_id.to_owned(),
            workspace: workspace.to_owned(),
            path: path.to_owned(),
            window: window.window_handle(),
            editor,
            content: None,
            editing: false,
            dirty: false,
            loading: true,
            saving: false,
            error: None,
            _subscriptions: vec![subscription, observe_app],
        };
        this.load(cx);
        this
    }

    fn writable(&self, cx: &gpui::App) -> bool {
        self.app.read(cx).can_write(&self.peer_id)
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let client = match self.app.read(cx).client(&self.peer_id) {
            Ok(client) => Arc::new(client),
            Err(e) => {
                self.loading = false;
                self.error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        self.loading = true;
        self.error = None;
        let workspace = self.workspace.clone();
        let path = self.path.clone();
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            async move { client.fs_read(&workspace, &path).await },
            |this, result, cx| {
                this.loading = false;
                match result {
                    Ok(content) => this.set_content(content, cx),
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    /// 把文本装进编辑器并回到只读状态。`set_value` 需要 `Window`，经窗口句柄取得。
    fn set_content(&mut self, content: FileContent, cx: &mut Context<Self>) {
        self.editing = false;
        self.dirty = false;
        let editor = self.editor.clone();
        let text = content.content.clone();
        let _ = self.window.update(cx, move |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_value(text, window, cx);
                editor.set_readonly(true, cx);
            });
        });
        self.content = Some(content);
    }

    fn on_editor_event(&mut self, ev: &InputEvent, _: &mut Window, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Change if self.editing => {
                let dirty = self
                    .content
                    .as_ref()
                    .is_some_and(|c| self.editor.read(cx).value().as_ref() != c.content.as_str());
                if dirty != self.dirty {
                    self.dirty = dirty;
                    cx.notify();
                }
            }
            InputEvent::Focus if self.editing && !self.saving => platform::show_keyboard(),
            InputEvent::Blur => platform::hide_keyboard(),
            _ => {}
        }
    }

    /// 允许编辑的条件：桌面端允许远程写入，且文件是完整的文本。
    fn can_edit(&self, cx: &gpui::App) -> bool {
        self.writable(cx)
            && self
                .content
                .as_ref()
                .is_some_and(|c| !c.binary && !c.truncated)
    }

    fn start_editing(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit(cx) {
            return;
        }
        let editor = self.editor.clone();
        let _ = self.window.update(cx, move |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_readonly(false, cx);
                editor.focus(window, cx);
            });
        });
        self.editing = true;
        cx.notify();
    }

    fn cancel_editing(&mut self, cx: &mut Context<Self>) {
        platform::hide_keyboard();
        if let Some(content) = self.content.take() {
            self.set_content(content, cx);
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving || !self.can_edit(cx) {
            return;
        }
        let client = match self.app.read(cx).client(&self.peer_id) {
            Ok(client) => Arc::new(client),
            Err(e) => {
                self.app.update(cx, |app, cx| app.toast_error(&e, cx));
                return;
            }
        };
        let text = self.editor.read(cx).value().to_string();
        self.saving = true;
        // 保存期间锁住编辑器，避免并发输入在成功回调时被静默丢弃。
        let editor = self.editor.clone();
        let _ = self.window.update(cx, move |_, _, cx| {
            editor.update(cx, |editor, cx| editor.set_readonly(true, cx));
        });
        let saved = text.clone();
        let workspace = self.workspace.clone();
        let path = self.path.clone();
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            async move { client.fs_write(&workspace, &path, &text).await },
            move |this, result, cx| {
                this.saving = false;
                match result {
                    Ok(_) => {
                        platform::hide_keyboard();
                        if let Some(content) = this.content.as_mut() {
                            content.content.clone_from(&saved);
                            content.size = saved.len() as u64;
                        }
                        this.editing = false;
                        this.dirty = false;
                        this.app
                            .update(cx, |app, cx| app.toast(ToastLevel::Success, "已保存", cx));
                    }
                    Err(e) => {
                        let editor = this.editor.clone();
                        let _ = this.window.update(cx, move |_, _, cx| {
                            editor.update(cx, |editor, cx| editor.set_readonly(false, cx));
                        });
                        this.app.update(cx, |app, cx| app.toast_error(&e, cx));
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).value().to_string();
        let result = platform::clipboard_write(&text);
        self.app.update(cx, |app, cx| match result {
            Ok(()) => app.toast(ToastLevel::Success, "已复制全文", cx),
            Err(e) => app.toast(ToastLevel::Error, e, cx),
        });
    }

    fn file_name(&self) -> &str {
        self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path)
    }
}

impl EventEmitter<Nav> for FileView {}

impl Render for FileView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(content) = &self.content else {
            let mut waiting = pageless(cx).p_4().gap_2();
            if let Some(msg) = &self.error {
                waiting = waiting.child(error_box(msg.clone(), cx)).child(
                    Button::new("file-retry")
                        .outline()
                        .small()
                        .label("重试")
                        .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                );
            }
            if self.loading {
                waiting = waiting.child(loading_row("正在读取文件…", cx));
            }
            return waiting;
        };
        // 只拷贝三个标量字段，避免每次击键克隆整份（最高 1 MiB）文件内容。
        let (size, binary, truncated) = (content.size, content.binary, content.truncated);
        let writable = self.writable(cx);
        let can_edit = writable && !binary && !truncated;
        let mut meta: Vec<AnyElement> = vec![pill(human_size(size), theme.muted_foreground)];
        if binary {
            meta.push(pill("二进制", theme.warning));
        }
        if truncated {
            meta.push(pill("文件过大，已截断", theme.warning));
        }
        if self.dirty {
            meta.push(pill("未保存", theme.warning));
        }
        let actions = if self.editing {
            vec![
                div().flex_1().child(
                    Button::new("file-cancel")
                        .outline()
                        .small()
                        .w_full()
                        .label("放弃修改")
                        .disabled(self.saving)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_editing(cx))),
                ),
                div().flex_1().child(
                    Button::new("file-save")
                        .primary()
                        .small()
                        .w_full()
                        .label(if self.saving {
                            "保存中…"
                        } else {
                            "保存"
                        })
                        .disabled(self.saving || !self.dirty)
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                ),
            ]
        } else {
            vec![
                div().flex_1().child(
                    Button::new("file-edit")
                        .outline()
                        .small()
                        .w_full()
                        .icon(IconName::Settings)
                        .label("编辑")
                        .disabled(!can_edit)
                        .on_click(cx.listener(|this, _, _, cx| this.start_editing(cx))),
                ),
                div().flex_1().child(
                    Button::new("file-copy")
                        .outline()
                        .small()
                        .w_full()
                        .icon(IconName::Copy)
                        .label("复制")
                        .disabled(binary)
                        .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                ),
            ]
        };
        let header = div()
            .flex_none()
            .px_4()
            .pt_2()
            .pb_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .truncate()
                    .child(self.file_name().to_owned()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .child(self.path.clone()),
            )
            .child(div().flex().flex_row().flex_wrap().gap_1().children(meta))
            .when(!can_edit && writable, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("只能预览：二进制或被截断的文件不能在移动端编辑"),
                )
            })
            .when(!writable, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.warning)
                        .child("只读：桌面端未允许远程写入"),
                )
            })
            .child(div().flex().flex_row().gap_2().children(actions));
        pageless(cx)
            .child(header)
            .when(binary, |d| {
                d.child(
                    div()
                        .px_4()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("二进制文件，无法在移动端预览。"),
                )
            })
            .when(!binary, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .border_t_1()
                        .border_color(theme.border)
                        .child(
                            Editor::new(&self.editor)
                                .size_full()
                                .readonly(!self.editing || self.saving)
                                .appearance(false),
                        ),
                )
            })
    }
}

/// 不带滚动的外层容器：文件页由编辑器自己滚动。
fn pageless(cx: &gpui::App) -> gpui::Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(cx.theme().background)
}
