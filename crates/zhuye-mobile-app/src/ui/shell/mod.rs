//! 导航壳：屏幕栈、顶栏、轻提示与深链分发。
//!
//! 只有栈顶屏幕会被渲染；被盖住的屏幕实体仍然存活（例如从会话页触发深链打开添加设备页时，
//! 原会话流仍保留在栈中）。当前只有设备详情页会打开会话或终端，同一时刻最多存活 1 个会话或终端实体。
//! 屏幕之间不互相引用，一律通过 [`Nav`] 事件交给这里处理。

mod guards;
mod screen;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod seed;
mod toast;

use std::time::{Duration, Instant};

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Subscription, Window,
    WindowVisibility, div, prelude::*, px,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{IconName, Sizable, StyledExt};
use zhuye_mobile_core::RuntimeHandle;

use screen::Screen;

use crate::platform::{self, ScanResult};
use crate::state::{AppState, Nav, Route, ToastLevel};
use crate::theme;
use crate::ui::header_bar;
use crate::ui::peers::{AddPeerView, PeersView};
use crate::ui::session::{ChatView, PeerDetailView};
use crate::ui::terminal::TerminalView;
use crate::ui::workspace::{FileView, FilesView, GitView, SearchView};

/// 轮询深链与扫码收件箱的间隔：平台回调来自其他线程，无法直接唤醒界面线程。
const LINK_POLL_INTERVAL: Duration = Duration::from_millis(250);
/// 回前台自动刷新的最小间隔：快速来回切换（如拉下通知栏）时不重复拉取。
const AUTO_REFRESH_MIN_INTERVAL: Duration = Duration::from_secs(2);

/// 系统返回键（Android 返回键被 gpui-mobile 映射为 `escape`）的分流决策。
///
/// 优先级：先收起软键盘 → 再退一级导航 → 根屏时退到后台。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackAction {
    HideKeyboard,
    Pop,
    Background,
}

fn decide_back_action(keyboard_height: f32, stack_depth: usize) -> BackAction {
    if keyboard_height > 0.0 {
        BackAction::HideKeyboard
    } else if stack_depth > 1 {
        BackAction::Pop
    } else {
        BackAction::Background
    }
}

pub struct AppShell {
    app: Option<Entity<AppState>>,
    /// 网络运行时启动失败时保留错误文案，展示可重试错误页而非 panic/abort（L5）。
    init_error: Option<String>,
    window: gpui::AnyWindowHandle,
    focus_handle: FocusHandle,
    /// 屏幕与对应的 `Nav` 订阅成对存放，弹栈/替换时自动注销，防止内存与事件泄漏。
    stack: Vec<(Screen, Subscription)>,
    /// 上一次回前台自动刷新的时间，用于节流。
    last_auto_refresh: Option<Instant>,
    _subscriptions: Vec<Subscription>,
}

impl AppShell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            app: None,
            init_error: None,
            window: window.window_handle(),
            focus_handle: cx.focus_handle(),
            stack: Vec::new(),
            last_auto_refresh: None,
            _subscriptions: Vec::new(),
        };
        this.try_start(true, window, cx);
        window.focus(&this.focus_handle, cx);
        this
    }

    fn try_start(&mut self, initial_boot: bool, window: &mut Window, cx: &mut Context<Self>) {
        let runtime = match RuntimeHandle::new() {
            Ok(runtime) => runtime,
            Err(e) => {
                log::error!("启动网络线程失败：{e}");
                self.init_error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        let app = cx.new(|cx| AppState::new(runtime, cx));
        let warnings = app.update(cx, |state, _| state.take_startup_warnings());
        for msg in warnings {
            app.update(cx, |state, cx| state.toast(ToastLevel::Error, msg, cx));
        }
        platform::install_http_client(app.read(cx).runtime.clone(), cx);
        let observe_app = cx.observe(&app, |_, _, cx| cx.notify());
        let peers = cx.new(|cx| PeersView::new(app.clone(), window, cx));
        let root_screen = Screen::Peers(peers);
        let root_sub = Self::subscribe_screen(&root_screen, window, cx);
        self.app = Some(app);
        self.init_error = None;
        self.stack = vec![(root_screen, root_sub)];
        self._subscriptions = vec![observe_app];
        // 回到前台（iOS didBecomeActive / Android Resume 都会走到这里）时立即排空原生回调并刷新栈顶屏幕。
        let observe_visibility =
            cx.observe_window_visibility(window, |this, visible, window, cx| {
                if visible == WindowVisibility::Visible {
                    this.drain_native_events(window, cx);
                    this.refresh_top(cx);
                }
            });
        self._subscriptions.push(observe_visibility);
        self.poll_native_events(cx);
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        seed::apply_seed(self, window, cx);
        // 启动时带来的外部深链：仅预填地址，不自动探测，防止恶意网页借机发起请求或携带已存口令（M1）。
        if initial_boot
            && let Some(link) = platform::init_deep_links()
            && let Some(prefill) = platform::parse_deep_link(&link)
        {
            self.open_deep_link(prefill, false, window, cx);
        }
        cx.notify();
    }

    fn open_deep_link(
        &mut self,
        prefill: String,
        auto_probe: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.app.is_none() {
            return;
        }
        let route = Route::AddPeer {
            prefill: Some(prefill),
            auto_probe,
        };
        // 避免销毁正在运行的会话页；仅在栈顶已是添加设备页时原地替换。
        if matches!(self.stack.last(), Some((Screen::AddPeer(_), _))) {
            self.handle_nav(Nav::Replace(route), window, cx);
        } else {
            self.push(route, window, cx);
        }
    }

    fn handle_scan_result(
        &mut self,
        result: ScanResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(app) = self.app.clone() else {
            return;
        };
        match result {
            ScanResult::Code(raw) => match platform::parse_scanned_pairing(&raw) {
                Ok(link) => self.open_deep_link(link, true, window, cx),
                Err(msg) => app.update(cx, |app, cx| app.toast(ToastLevel::Error, msg, cx)),
            },
            ScanResult::Error(msg) => {
                app.update(cx, |app, cx| app.toast(ToastLevel::Error, msg, cx))
            }
            ScanResult::Cancelled => {}
        }
    }

    fn drain_native_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.app.is_none() {
            return;
        }
        while let Some(link) =
            platform::take_pending_link().and_then(|link| platform::parse_deep_link(&link))
        {
            self.open_deep_link(link, false, window, cx);
        }
        while let Some(result) = platform::take_pending_scan() {
            self.handle_scan_result(result, window, cx);
        }
    }

    /// 订阅某屏发出的导航事件。
    fn subscribe_screen(
        screen: &Screen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        match screen {
            Screen::Peers(v) => Self::track(v, window, cx),
            Screen::AddPeer(v) => Self::track(v, window, cx),
            Screen::PeerDetail(v) => Self::track(v, window, cx),
            Screen::Chat(v) => Self::track(v, window, cx),
            Screen::Files(v) => Self::track(v, window, cx),
            Screen::File(v) => Self::track(v, window, cx),
            Screen::Search(v) => Self::track(v, window, cx),
            Screen::Git(v) => Self::track(v, window, cx),
            Screen::Terminal(v) => Self::track(v, window, cx),
        }
    }

    fn track<V: 'static + EventEmitter<Nav>>(
        view: &Entity<V>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(view, window, |this, _view, nav: &Nav, window, cx| {
            this.handle_nav(nav.clone(), window, cx);
        })
    }

    /// 定时排空深链与扫码收件箱（打开窗口需要 `Window`，所以绕道窗口句柄）。
    fn poll_native_events(&self, cx: &mut Context<Self>) {
        if !platform::IS_MOBILE {
            return;
        }
        let shell = cx.weak_entity();
        let window = self.window;
        cx.spawn(async move |_this, cx| {
            loop {
                cx.background_executor().timer(LINK_POLL_INTERVAL).await;
                if shell.upgrade().is_none() {
                    break;
                }
                let link =
                    platform::take_pending_link().and_then(|link| platform::parse_deep_link(&link));
                let scan = platform::take_pending_scan();
                if link.is_none() && scan.is_none() {
                    continue;
                }
                let ok = cx.update(|cx: &mut App| {
                    window
                        .update(cx, |_, window, cx| {
                            shell
                                .update(cx, |shell, cx| {
                                    if let Some(link) = link {
                                        shell.open_deep_link(link, false, window, cx);
                                    }
                                    if let Some(result) = scan {
                                        shell.handle_scan_result(result, window, cx);
                                    }
                                })
                                .is_ok()
                        })
                        .unwrap_or(false)
                });
                if !ok {
                    break;
                }
            }
        })
        .detach();
    }

    fn handle_nav(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        match nav {
            Nav::Push(route) => self.push(route, window, cx),
            Nav::Pop => self.request_pop(window, cx),
            Nav::Replace(route) => {
                if self.stack.len() > 1 {
                    self.stack.pop();
                }
                self.push(route, window, cx);
            }
            Nav::Toast { level, message } => {
                if let Some(app) = &self.app {
                    app.update(cx, |app, cx| app.toast(level, message, cx));
                }
            }
        }
    }

    fn push(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        let Some(app) = self.app.clone() else {
            return;
        };
        let screen = match &route {
            Route::AddPeer {
                prefill,
                auto_probe,
            } => {
                Screen::AddPeer(cx.new(|cx| {
                    AddPeerView::new(app.clone(), prefill.clone(), *auto_probe, window, cx)
                }))
            }
            Route::PeerDetail { peer_id } => Screen::PeerDetail(
                cx.new(|cx| PeerDetailView::new(app.clone(), peer_id, window, cx)),
            ),
            Route::Chat { peer_id, chat } => Screen::Chat(
                cx.new(|cx| ChatView::new(app.clone(), peer_id, chat.clone(), window, cx)),
            ),
            Route::Files {
                peer_id,
                workspace,
                path,
            } => Screen::Files(cx.new(|cx| {
                FilesView::new(app.clone(), peer_id, workspace, path.clone(), window, cx)
            })),
            Route::File {
                peer_id,
                workspace,
                path,
            } => Screen::File(
                cx.new(|cx| FileView::new(app.clone(), peer_id, workspace, path, window, cx)),
            ),
            Route::Search { peer_id, workspace } => {
                let peer_id = peer_id.clone();
                let workspace = workspace.clone();
                Screen::Search(
                    cx.new(|cx| SearchView::new(app.clone(), &peer_id, &workspace, window, cx)),
                )
            }
            Route::Git { peer_id, workspace } => {
                let peer_id = peer_id.clone();
                let workspace = workspace.clone();
                Screen::Git(
                    cx.new(|cx| GitView::new(app.clone(), &peer_id, &workspace, window, cx)),
                )
            }
            Route::Terminal { peer_id, workspace } => {
                let peer_id = peer_id.clone();
                let workspace = workspace.clone();
                Screen::Terminal(
                    cx.new(|cx| TerminalView::new(app.clone(), &peer_id, &workspace, window, cx)),
                )
            }
        };
        let sub = Self::subscribe_screen(&screen, window, cx);
        self.stack.push((screen, sub));
        platform::hide_keyboard();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn pop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
        platform::hide_keyboard();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// 系统返回键（Android 返回键 → `escape` 击键）：见 [`decide_back_action`]。
    fn handle_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match decide_back_action(platform::keyboard_height(), self.stack.len()) {
            BackAction::HideKeyboard => {
                platform::hide_keyboard();
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            BackAction::Pop => self.request_pop(window, cx),
            BackAction::Background => {
                // 已在根屏：按系统惯例退到后台（不杀进程，回前台时走可见性刷新）。
                platform::move_task_to_back();
            }
        }
    }

    /// 回到前台时刷新栈顶屏幕的数据（会话快照 / 设备摘要与列表）。
    fn refresh_top(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some(last) = self.last_auto_refresh
            && now.duration_since(last) < AUTO_REFRESH_MIN_INTERVAL
        {
            return;
        }
        match self.stack.last() {
            Some((Screen::Chat(chat), _)) => {
                self.last_auto_refresh = Some(now);
                chat.update(cx, |chat, cx| chat.refresh(false, cx));
            }
            Some((Screen::PeerDetail(detail), _)) => {
                self.last_auto_refresh = Some(now);
                detail.update(cx, |detail, cx| detail.refresh(cx));
            }
            _ => {}
        }
    }
}

impl Render for AppShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (safe_top, safe_bottom) = platform::safe_area();
        let p = theme::palette();
        let init_error = self.init_error.clone();
        let (title, own_header) = if init_error.is_some() {
            ("ZhuYe Mobile", false)
        } else {
            self.stack
                .last()
                .map(|(screen, _)| (screen.title(), screen.uses_own_header()))
                .unwrap_or_default()
        };
        let can_back = self.stack.len() > 1;
        let body = match init_error {
            Some(err) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .px_6()
                .child(crate::ui::error_box(
                    format!("网络运行时启动失败：{err}"),
                    cx,
                ))
                .child(
                    Button::new("shell-retry-init")
                        .primary()
                        .label("重试启动")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.try_start(false, window, cx)),
                        ),
                ),
            None => div()
                .flex_1()
                .min_h_0()
                .children(self.stack.last().map(|(screen, _)| screen.view())),
        };
        div()
            .id("app-shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.fg)
            // 系统返回键（gpui-mobile 把 Android 的 KEYCODE_BACK 映射为 escape）：
            // 对话框自身会先消费 escape；其余未消费的按键沿焦点路径冒泡到这里，
            // 必须 stop_propagation，否则 Android 会继续把返回键交给 Activity。
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.handle_back(window, cx);
                }
            }))
            .when(safe_top > 0.0, |d| {
                d.child(div().w_full().flex_none().h(px(safe_top)).bg(p.bg_2))
            })
            .when(!own_header, |d| {
                d.child(
                    header_bar()
                        .when(can_back, |d| {
                            d.child(
                                Button::new("nav-back")
                                    .ghost()
                                    .small()
                                    .icon(IconName::ArrowLeft)
                                    .accessibility_label("返回")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.request_pop(window, cx)
                                    })),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .when(!can_back, |d| d.px_2())
                                .text_base()
                                .font_semibold()
                                .text_color(p.fg)
                                .truncate()
                                .child(title),
                        ),
                )
            })
            .child(body)
            .when(safe_bottom > 0.0, |d| {
                d.child(div().w_full().flex_none().h(px(safe_bottom)).bg(p.bg))
            })
            .children(
                self.app
                    .as_ref()
                    .map(|app| toast::render_toasts(app, safe_bottom, cx)),
            )
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
