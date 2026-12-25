//! 文件预览与编辑：`POST /v1/fs/read` 读取；可写且是完整的文本文件时允许编辑并 `POST /v1/fs/write` 保存。
//!
//! 预览与编辑共用同一个虚拟化的代码编辑器组件（只读 ↔ 可写），大文件不会整段参与布局。
//! 二进制文件与被桌面端截断的文件只读，避免把残缺内容写回去。

use std::sync::Arc;

use gpui::{
    AnyElement, AnyWindowHandle, Context, Entity, EventEmitter, Subscription, Window, div,
    prelude::*, px,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    ActiveTheme, Disableable, IconName, Sizable, StyledExt,
    input::{Editor, EditorState, InputEvent},
};
use zhuye_mobile_core::protocol::FileContent;

use crate::platform;
use crate::state::{AppState, Nav, ToastLevel, spawn_io};
use crate::theme;
use crate::ui::{error_box, header_bar, human_size, loading_row, pill, status_dot};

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
    /// 文件读取请求代际号：避免连续重试时旧响应覆盖新结果。
    request_id: u64,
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
            request_id: 0,
            error: None,
            _subscriptions: vec![subscription, observe_app],
        };
        this.load(cx);
        this
    }

    pub(crate) fn save_state(&self) -> (bool, bool) {
        (self.saving, self.dirty)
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
        self.request_id = self.request_id.wrapping_add(1);
        let req_id = self.request_id;
        self.loading = true;
        self.error = None;
        let workspace = self.workspace.clone();
        let path = self.path.clone();
        let need_status = !self.app.read(cx).status_known(&self.peer_id);
        let peer_id = self.peer_id.clone();
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            async move {
                if need_status {
                    let (status_res, file_res) =
                        futures::future::join(client.status(), client.fs_read(&workspace, &path))
                            .await;
                    Ok((status_res.ok(), file_res))
                } else {
                    Ok((None, client.fs_read(&workspace, &path).await))
                }
            },
            move |this, result, cx| {
                if this.request_id != req_id {
                    return;
                }
                // 外层 `Err` 是网络任务被取消；内层才是状态与文件各自的请求结果。
                let (peer_status, content) = match result {
                    Ok(pair) => pair,
                    Err(e) => {
                        this.loading = false;
                        this.error = Some(e.to_string());
                        cx.notify();
                        return;
                    }
                };
                if let Some(status) = peer_status {
                    this.app
                        .update(cx, |app, cx| app.note_status(&peer_id, status, cx));
                }
                this.loading = false;
                match content {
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
                        if this.editing && this.writable(cx) {
                            let editor = this.editor.clone();
                            let _ = this.window.update(cx, move |_, _, cx| {
                                editor.update(cx, |editor, cx| editor.set_readonly(false, cx));
                            });
                        }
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
        let p = theme::palette();
        let mono = cx.theme().mono_font_family.clone();
        let name = self.file_name().to_owned();
        let Some(content) = &self.content else {
            let waiting = pageless().child(
                header_bar()
                    .child(
                        Button::new("file-back")
                            .ghost()
                            .small()
                            .icon(IconName::ArrowLeft)
                            .accessibility_label("返回")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::Pop))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_semibold()
                            .text_color(p.fg)
                            .truncate()
                            .child(name),
                    ),
            );
            let mut body = div().flex_1().p_4().flex().flex_col().gap_2();
            if let Some(msg) = &self.error {
                body = body.child(error_box(msg.clone(), cx)).child(
                    div().flex().child(
                        Button::new("file-retry")
                            .outline()
                            .small()
                            .label("重试")
                            .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                    ),
                );
            }
            if self.loading {
                body = body.child(loading_row("正在读取文件…", cx));
            }
            return waiting.child(body);
        };
        // 只拷贝三个标量字段，避免每次击键克隆整份（最高 1 MiB）文件内容。
        let (size, binary, truncated) = (content.size, content.binary, content.truncated);
        let writable = self.writable(cx);
        let can_edit = writable && !binary && !truncated;
        let mut meta: Vec<AnyElement> = vec![pill(human_size(size), p.fg_3)];
        if binary {
            meta.push(pill("二进制", p.warn));
        }
        if truncated {
            meta.push(pill("已截断", p.warn));
        }
        if !writable {
            if self.app.read(cx).status_known(&self.peer_id) {
                meta.push(pill("只读", p.warn));
            } else {
                meta.push(pill("检测权限中", p.fg_4));
            }
        }

        let mut bar = header_bar()
            .child(
                Button::new("file-back")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .accessibility_label("返回")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::Pop))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .min_w_0()
                            .text_sm()
                            .font_semibold()
                            .text_color(p.fg)
                            .truncate()
                            .child(name),
                    )
                    .when(self.dirty, |d| d.child(status_dot(p.accent, 7.0))),
            );
        if self.editing {
            bar = bar
                .child(
                    Button::new("file-cancel")
                        .ghost()
                        .small()
                        .label("取消")
                        .disabled(self.saving)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_editing(cx))),
                )
                .child(
                    Button::new("file-save")
                        .primary()
                        .small()
                        .label(if self.saving { "保存中" } else { "保存" })
                        .disabled(self.saving || !self.dirty)
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                );
        } else {
            bar = bar
                .child(
                    Button::new("file-copy")
                        .ghost()
                        .small()
                        .icon(IconName::Copy)
                        .accessibility_label("复制全文")
                        .disabled(binary)
                        .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                )
                .child(
                    Button::new("file-edit")
                        .outline()
                        .small()
                        .label("编辑")
                        .disabled(!can_edit)
                        .on_click(cx.listener(|this, _, _, cx| this.start_editing(cx))),
                );
        }

        let meta_strip = div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(14.0))
            .py(px(6.0))
            .bg(p.bg)
            .border_b_1()
            .border_color(p.line_subtle)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(mono)
                    .text_size(px(11.0))
                    .text_color(p.fg_4)
                    .truncate()
                    .child(self.path.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .children(meta),
            );

        pageless()
            .child(bar)
            .child(meta_strip)
            .when(binary, |d| {
                d.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px_4()
                        .text_sm()
                        .text_color(p.fg_3)
                        .child("二进制文件，无法在移动端预览。"),
                )
            })
            .when(!binary, |d| {
                d.child(
                    div().flex_1().min_h_0().bg(p.term_bg).child(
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
fn pageless() -> gpui::Div {
    div().size_full().flex().flex_col().bg(theme::palette().bg)
}
