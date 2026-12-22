//! 工作区搜索：`POST /v1/search {workspace, query, max_results}`，结果列出 `路径:行号` 与上下文，点进文件预览。

use std::sync::Arc;

use gpui::{AnyElement, Context, Entity, EventEmitter, Subscription, Window, div, prelude::*, px};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt,
    input::{Input, InputEvent, InputState},
};
use zhuye_mobile_core::protocol::{FileSearchHit, FileSearchResult};

use crate::platform;
use crate::state::{AppState, Nav, Route, ToastLevel, spawn_io};
use crate::theme::{self, CARD_RADIUS, COMPOSER_RADIUS};
use crate::ui::{code_surface, empty_hint, error_box, keyed, loading_row, page, pill};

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
            let state = InputState::new(window, cx).placeholder("搜索关键词…");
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
        let p = theme::palette();
        let mono = cx.theme().mono_font_family.clone();
        let mono_size = cx.theme().mono_font_size;
        let peer_id = self.peer_id.clone();
        let workspace = self.workspace.clone();
        let path = hit.path.clone();
        div()
            .id(keyed("hit", format!("{ix}:{}:{}", hit.path, hit.line)))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(p.line_subtle)
            .bg(p.surface)
            .cursor_pointer()
            .hover(|style| style.bg(p.surface_2).border_color(p.line))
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
                            .flex_none()
                            .text_color(p.fg_3),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(p.fg)
                            .truncate()
                            .child(hit.path.clone()),
                    )
                    .child(pill(format!(":{}", hit.line), p.accent)),
            )
            .child(
                code_surface().px(px(10.0)).py(px(7.0)).child(
                    div()
                        .font_family(mono)
                        .text_size(mono_size)
                        .text_color(p.fg_2)
                        .truncate()
                        .child(hit.context.trim().to_owned()),
                ),
            )
            .into_any_element()
    }
}

impl EventEmitter<Nav> for SearchView {}

impl Render for SearchView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette();
        let empty_query = self.query.read(cx).value().trim().is_empty();
        let can_search = !empty_query && !self.searching;
        let mut body = page("search-page").child(
            div()
                .w_full()
                .min_h(px(44.0))
                .flex()
                .items_center()
                .gap_2()
                .pl(px(14.0))
                .pr(px(5.0))
                .py(px(4.0))
                .rounded(px(COMPOSER_RADIUS))
                .border_1()
                .border_color(p.line)
                .bg(p.surface)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.query).appearance(false)),
                )
                .child(
                    div()
                        .id("search-run")
                        .w(px(34.0))
                        .h(px(34.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(if can_search { p.accent } else { p.fill })
                        .text_color(if can_search { p.on_accent } else { p.fg_4 })
                        .when(can_search, |d| {
                            d.cursor_pointer().hover(|s| s.bg(p.accent_hover)).on_click(
                                cx.listener(|this, _, _, cx| {
                                    platform::hide_keyboard();
                                    this.search(cx)
                                }),
                            )
                        })
                        .child(Icon::new(IconName::Search).small()),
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
                .px(px(2.0))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(p.fg_4)
                        .child(format!("{} 处匹配", result.hits.len())),
                )
                .children(result.truncated.then(|| pill("已截断", p.warn))),
        )
        .children(hits)
    }
}
