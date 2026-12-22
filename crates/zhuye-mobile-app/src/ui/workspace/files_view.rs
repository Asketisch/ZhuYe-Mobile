//! 工作区文件列表：按目录逐级浏览，目录点进下一层，文件点开预览。
//!
//! 每一级目录都是导航栈上的一个新屏幕，返回键天然就是「回到上级」。
//! 数据来自 `POST /v1/fs/list`，行为对齐 PWA `app_workspace.js` 的文件页。

use std::sync::Arc;

use gpui::{AnyElement, Context, Entity, EventEmitter, Window, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IconName, Sizable};
use zhuye_mobile_core::protocol::{DirListing, FsEntry};

use crate::state::{AppState, Nav, Route, spawn_io};
use crate::ui::{empty_hint, error_box, human_size, keyed, loading_row, page, section_title};

pub struct FilesView {
    app: Entity<AppState>,
    peer_id: String,
    workspace: String,
    /// `None` 表示工作区根目录。
    path: Option<String>,
    listing: Option<DirListing>,
    loading: bool,
    request_id: u64,
    error: Option<String>,
}

impl FilesView {
    pub fn new(
        app: Entity<AppState>,
        peer_id: &str,
        workspace: &str,
        path: Option<String>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            app,
            peer_id: peer_id.to_owned(),
            workspace: workspace.to_owned(),
            path,
            listing: None,
            loading: false,
            request_id: 0,
            error: None,
        };
        this.load(cx);
        this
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
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            // 与 PWA 一致：每次只取当前目录的直接子条目（不传时上游会递归 4 层平铺返回）。
            async move { client.fs_list(&workspace, path.as_deref(), Some(1)).await },
            move |this, result, cx| {
                if this.request_id != req_id {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(listing) => this.listing = Some(listing),
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    /// 相对工作区根目录的显示路径（校验分隔符边界，兼容 `/` 与 `\`）。
    fn relative(&self) -> String {
        let Some(path) = &self.path else {
            return ".".into();
        };
        let ws = self.workspace.trim_end_matches(['/', '\\']);
        let rel = if path == ws {
            ""
        } else if let Some(rest) = path.strip_prefix(ws)
            && rest.starts_with(['/', '\\'])
        {
            rest.trim_start_matches(['/', '\\'])
        } else {
            path.as_str()
        };
        if rel.is_empty() {
            ".".into()
        } else {
            rel.to_owned()
        }
    }

    fn entry_row(&self, entry: &FsEntry, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dir = entry.is_dir();
        let name = entry
            .name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&entry.name)
            .to_owned();
        let path = entry.path.clone();
        let (sub, icon) = if dir {
            (String::new(), IconName::Folder)
        } else {
            (human_size(entry.size), IconName::FileText)
        };
        let peer_id = self.peer_id.clone();
        let workspace = self.workspace.clone();
        div()
            .id(keyed("entry", path.clone()))
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(|style| style.bg(theme.accent))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(Nav::Push(if dir {
                    Route::Files {
                        peer_id: peer_id.clone(),
                        workspace: workspace.clone(),
                        path: Some(path.clone()),
                    }
                } else {
                    Route::File {
                        peer_id: peer_id.clone(),
                        workspace: workspace.clone(),
                        path: path.clone(),
                    }
                }));
            }))
            .child(Icon::new(icon).small().text_color(if dir {
                theme.info
            } else {
                theme.muted_foreground
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().text_sm().truncate().child(name))
                    .when(!dir, |d| {
                        d.child(
                            div()
                                .ml_auto()
                                .flex_none()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(sub),
                        )
                    }),
            )
            .when(dir, |d| {
                d.child(
                    Icon::new(IconName::ChevronRight)
                        .small()
                        .text_color(theme.muted_foreground),
                )
            })
            .into_any_element()
    }
}

impl EventEmitter<Nav> for FilesView {}

impl Render for FilesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let relative = self.relative();
        let mut body = page("files-page").child(
            div()
                .flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(Icon::new(IconName::Folder).small())
                        .child(div().truncate().child(relative)),
                )
                .child(
                    Button::new("files-refresh")
                        .ghost()
                        .small()
                        .icon(IconName::RefreshCw)
                        .accessibility_label("刷新")
                        .disabled(self.loading)
                        .loading(self.loading)
                        .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                ),
        );
        if let Some(msg) = &self.error {
            body = body.child(error_box(msg.clone(), cx));
        }
        if self.loading && self.listing.is_none() {
            body = body.child(loading_row("正在读取目录…", cx));
        }
        let Some(listing) = &self.listing else {
            return body;
        };
        if listing.truncated {
            body = body.child(section_title("条目过多，只显示了前一部分", cx));
        }
        // 目录在前、文件在后，各自按名称排序，便于扫读。
        let mut entries = listing.direct_children();
        if entries.is_empty() {
            body = body.child(empty_hint("空目录", cx));
        }
        entries.sort_by(|a, b| {
            (!a.is_dir())
                .cmp(&(!b.is_dir()))
                .then_with(|| a.name.cmp(&b.name))
        });
        let rows: Vec<AnyElement> = entries
            .iter()
            .map(|entry| self.entry_row(entry, cx))
            .collect();
        body.children(rows)
    }
}
