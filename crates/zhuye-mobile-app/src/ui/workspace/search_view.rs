//! 工作区搜索：`POST /v1/search {workspace, query, max_results}`，结果列出 `路径:行号` 与上下文，点进文件预览。

use std::sync::Arc;

use gpui::{AnyElement, Context, Entity, EventEmitter, Subscription, Window, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable,
    input::{Input, InputEvent, InputState},
};
use zhuye_mobile_core::protocol::{FileSearchHit, FileSearchResult};

use crate::platform;
use crate::state::{AppState, Nav, Route, ToastLevel, spawn_io};
use crate::ui::{empty_hint, error_box, keyed, loading_row, page, pill};

/// 最多取回的匹配数：取上游的默认上限（PWA 固定请求 40 条）。
const MAX_RESULTS: usize = 200;

pub struct SearchView {
    app: Entity<AppState>,
    peer_id: String,
    workspace: String,
    query: Entity<InputState>,
    result: Option<FileSearchResult>,
    searching: bool,
    request_id: u64,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl SearchView {
    pub fn new(
        app: Entity<AppState>,
        peer_id: &str,
        workspace: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| {
            let state = InputState::new(window, cx).placeholder("搜索关键词");
            state.focus(window, cx);
            state
        });
        let subscription = cx.subscribe_in(&query, window, |this, _, ev, window, cx| {
            this.on_input_event(ev, window, cx)
        });
        Self {
            app,
            peer_id: peer_id.to_owned(),
            workspace: workspace.to_owned(),
            query,
            result: None,
            searching: false,
            request_id: 0,
            error: None,
            _subscriptions: vec![subscription],
        }
    }

    fn on_input_event(&mut self, ev: &InputEvent, _: &mut Window, cx: &mut Context<Self>) {
        match ev {
            // 单行输入框的回车就是「搜索」。
            InputEvent::PressEnter { .. } => self.search(cx),
            InputEvent::Focus => platform::show_keyboard(),
            InputEvent::Blur => platform::hide_keyboard(),
            InputEvent::Change => cx.notify(),
        }
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let text = self.query.read(cx).value().trim().to_owned();
        if text.is_empty() {
            self.app.update(cx, |app, cx| {
                app.toast(ToastLevel::Info, "请输入搜索关键词", cx)
            });
            return;
        }
        let client = match self.app.read(cx).client(&self.peer_id) {
            Ok(client) => Arc::new(client),
            Err(e) => {
                self.searching = false;
                self.error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        self.request_id = self.request_id.wrapping_add(1);
        let req_id = self.request_id;
        self.searching = true;
        self.error = None;
        let workspace = self.workspace.clone();
        let runtime = self.app.read(cx).runtime.clone();
        spawn_io(
            cx,
            &runtime,
            async move { client.search(&workspace, &text, Some(MAX_RESULTS)).await },
            move |this, result, cx| {
                if this.request_id != req_id {
                    return;
                }
                this.searching = false;
                match result {
                    Ok(result) => this.result = Some(result),
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    /// 桌面预览的种子：填入关键词并立即搜索，走与手敲相同的路径。
    pub fn seed_search(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |state, cx| {
            state.set_value(query.to_owned(), window, cx)
        });
        self.search(cx);
    }

    fn hit_row(&self, ix: usize, hit: &FileSearchHit, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let peer_id = self.peer_id.clone();
        let workspace = self.workspace.clone();
        let path = hit.path.clone();
        div()
            .id(keyed("hit", format!("{ix}:{}:{}", hit.path, hit.line)))
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .cursor_pointer()
            .hover(|style| style.bg(theme.accent))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(Nav::Push(Route::File {
                    peer_id: peer_id.clone(),
                    workspace: workspace.clone(),
                    path: path.clone(),
                }));
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(IconName::FileText)
                            .small()
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .truncate()
                            .child(hit.path.clone()),
                    )
                    .child(pill(format!("第 {} 行", hit.line), theme.info)),
            )
            .child(
                div()
                    .font_family(theme.mono_font_family.clone())
                    .text_size(theme.mono_font_size)
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .child(hit.context.trim().to_owned()),
            )
            .into_any_element()
    }
}

impl EventEmitter<Nav> for SearchView {}

impl Render for SearchView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let empty_query = self.query.read(cx).value().trim().is_empty();
        let mut body = page("search-page").child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(Input::new(&self.query)))
                .child(
                    Button::new("search-run")
                        .primary()
                        .small()
                        .icon(IconName::Search)
                        .label(if self.searching {
                            "搜索中…"
                        } else {
                            "搜索"
                        })
                        .disabled(empty_query || self.searching)
                        .on_click(cx.listener(|this, _, _, cx| {
                            platform::hide_keyboard();
                            this.search(cx)
                        })),
                ),
        );
        if let Some(msg) = &self.error {
            body = body.child(error_box(msg.clone(), cx));
        }
        if self.searching {
            body = body.child(loading_row("正在搜索…", cx));
        }
        let Some(result) = &self.result else {
            return body.child(empty_hint(format!("在 {} 中搜索文本", self.workspace), cx));
        };
        if result.hits.is_empty() {
            return body.child(empty_hint(format!("没有找到「{}」", result.query), cx));
        }
        let hits: Vec<AnyElement> = result
            .hits
            .iter()
            .enumerate()
            .map(|(ix, hit)| self.hit_row(ix, hit, cx))
            .collect();
        body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("{} 处匹配", result.hits.len())),
                )
                .children(
                    result
                        .truncated
                        .then(|| pill("结果过多，已截断", theme.warning)),
                ),
        )
        .children(hits)
    }
}
