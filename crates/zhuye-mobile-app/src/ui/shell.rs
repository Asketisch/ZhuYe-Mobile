//! 导航壳：屏幕栈、顶栏、轻提示与深链分发。
//!
//! 只有栈顶屏幕会被渲染；被盖住的屏幕实体仍然存活（例如切到文件页时聊天流继续接收事件），
//! 回到前台时整体重绘。屏幕之间不互相引用，一律通过 [`Nav`] 事件交给这里处理。

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AnyView, AnyWindowHandle, App, Context, Entity, EventEmitter, KeyDownEvent,
    Subscription, Window, WindowVisibility, div, prelude::*, px,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, StyledExt};
use zhuye_mobile_core::PeerConfig;

use crate::platform;
use crate::state::{AppState, Nav, Route, Toast, ToastLevel};
use crate::ui::peers::{AddPeerView, PeersView};
use crate::ui::session::{ChatView, PeerDetailView};
use crate::ui::terminal::TerminalView;
use crate::ui::workspace::{FileView, FilesView, GitView, SearchView};

/// 轮询深链收件箱的间隔：平台回调来自其他线程，无法直接唤醒界面线程。
const LINK_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// 种子消息的延迟：等窗口打开、快照与握手完成后再发。
const SEND_DELAY: Duration = Duration::from_millis(2500);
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

/// 栈中的一屏。
#[derive(Clone)]
enum Screen {
    Peers(Entity<PeersView>),
    AddPeer(Entity<AddPeerView>),
    PeerDetail(Entity<PeerDetailView>),
    Chat(Entity<ChatView>),
    Files(Entity<FilesView>),
    File(Entity<FileView>),
    Search(Entity<SearchView>),
    Git(Entity<GitView>),
    Terminal(Entity<TerminalView>),
}

impl Screen {
    fn view(&self) -> AnyView {
        match self {
            Self::Peers(v) => v.clone().into(),
            Self::AddPeer(v) => v.clone().into(),
            Self::PeerDetail(v) => v.clone().into(),
            Self::Chat(v) => v.clone().into(),
            Self::Files(v) => v.clone().into(),
            Self::File(v) => v.clone().into(),
            Self::Search(v) => v.clone().into(),
            Self::Git(v) => v.clone().into(),
            Self::Terminal(v) => v.clone().into(),
        }
    }

    /// 顶栏标题。会话标题等动态信息由各屏在内容区自己展示。
    fn title(&self) -> &'static str {
        match self {
            Self::Peers(_) => "设备",
            Self::AddPeer(_) => "添加设备",
            Self::PeerDetail(_) => "设备详情",
            Self::Chat(_) => "会话",
            Self::Files(_) => "文件",
            Self::File(_) => "文件预览",
            Self::Search(_) => "搜索",
            Self::Git(_) => "Git",
            Self::Terminal(_) => "终端",
        }
    }
}

pub struct AppShell {
    app: Entity<AppState>,
    window: AnyWindowHandle,
    stack: Vec<Screen>,
    /// 上一次回前台自动刷新的时间，用于节流。
    last_auto_refresh: Option<Instant>,
    _subscriptions: Vec<Subscription>,
}

impl AppShell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let app = cx.new(AppState::new);
        let observe_app = cx.observe(&app, |_, _, cx| cx.notify());
        let peers = cx.new(|cx| PeersView::new(app.clone(), window, cx));
        let mut this = Self {
            app,
            window: window.window_handle(),
            stack: vec![Screen::Peers(peers)],
            last_auto_refresh: None,
            _subscriptions: vec![observe_app],
        };
        this.track_top(window, cx);
        // 回到前台（iOS didBecomeActive / Android Resume 都会走到这里）时刷新栈顶屏幕的数据，
        // 补齐后台期间错过的变化；断线重连由会话流自己负责。
        let observe_visibility = cx.observe_window_visibility(window, |this, visible, _, cx| {
            if visible == WindowVisibility::Visible {
                this.refresh_top(cx);
            }
        });
        this._subscriptions.push(observe_visibility);
        this.poll_deep_links(cx);
        this.apply_seed(window, cx);
        // 启动时带来的深链：`zhuye://add?url=…` 直接进添加设备页并预填。
        if let Some(link) = platform::init_deep_links()
            && let Some(prefill) = platform::parse_deep_link(&link)
        {
            this.handle_nav(
                Nav::Replace(Route::AddPeer {
                    prefill: Some(prefill),
                }),
                window,
                cx,
            );
        }
        this
    }

    /// 桌面预览：按环境变量种入设备并直达指定屏幕（见 [`platform::seed`]）。
    fn apply_seed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(seed) = platform::seed() else {
            return;
        };
        let peer_id = seed.peer.as_deref().and_then(|url| {
            let draft = match zhuye_mobile_core::pairing::parse_pairing_input(url) {
                Ok(draft) => draft,
                Err(e) => {
                    log::error!("ZHUYE_MOBILE_PEER 无法解析：{e}");
                    return None;
                }
            };
            let mut peer = PeerConfig::from_draft(&draft, Some("预览设备"));
            // 地址相同的旧记录沿用其 id，避免每次启动都多出一条。
            if let Some(existing) = self
                .app
                .read(cx)
                .peers
                .iter()
                .find(|p| p.base_url == peer.base_url)
            {
                peer.id = existing.id.clone();
            }
            let id = peer.id.clone();
            let saved = self.app.update(cx, |app, cx| app.upsert_peer(peer, cx));
            if let Err(e) = saved {
                log::error!("写入预览设备失败：{e}");
                return None;
            }
            Some(id)
        });
        let route = platform::seed_route(&seed, peer_id.as_deref().unwrap_or_default());
        if let Some(route) = route {
            self.push(route, window, cx);
        }
        // 自动发一条消息：等会话流连上后再发，走与手敲完全相同的路径。
        let send = seed
            .send
            .filter(|_| matches!(self.stack.last(), Some(Screen::Chat(_))));
        // 搜索页打开后自动执行一次搜索。
        let search = seed
            .search
            .filter(|_| matches!(self.stack.last(), Some(Screen::Search(_))));
        if send.is_some() || search.is_some() {
            let window = self.window;
            let top = self.stack.last().cloned();
            cx.spawn(async move |_this, cx| {
                cx.background_executor().timer(SEND_DELAY).await;
                cx.update(|cx: &mut App| {
                    let _ = window.update(cx, |_, window, cx| match (top.as_ref(), send, search) {
                        (Some(Screen::Chat(view)), Some(text), _) => {
                            view.update(cx, |chat, cx| chat.seed_send(text, window, cx))
                        }
                        (Some(Screen::Search(view)), _, Some(query)) => {
                            view.update(cx, |search, cx| search.seed_search(&query, window, cx))
                        }
                        _ => {}
                    });
                });
            })
            .detach();
        }
    }

    /// 订阅栈顶屏幕发出的导航事件。
    fn track_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(top) = self.stack.last() else {
            return;
        };
        match top {
            Screen::Peers(v) => Self::track(&mut self._subscriptions, v, window, cx),
            Screen::AddPeer(v) => Self::track(&mut self._subscriptions, v, window, cx),
            Screen::PeerDetail(v) => Self::track(&mut self._subscriptions, v, window, cx),
            Screen::Chat(v) => Self::track(&mut self._subscriptions, v, window, cx),
            Screen::Files(v) => Self::track(&mut self._subscriptions, v, window, cx),
            Screen::File(v) => Self::track(&mut self._subscriptions, v, window, cx),
            Screen::Search(v) => Self::track(&mut self._subscriptions, v, window, cx),
            Screen::Git(v) => Self::track(&mut self._subscriptions, v, window, cx),
            Screen::Terminal(v) => Self::track(&mut self._subscriptions, v, window, cx),
        }
    }

    fn track<V: 'static + EventEmitter<Nav>>(
        subscriptions: &mut Vec<Subscription>,
        view: &Entity<V>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sub = cx.subscribe_in(view, window, |this, _view, nav: &Nav, window, cx| {
            this.handle_nav(nav.clone(), window, cx);
        });
        subscriptions.push(sub);
    }

    /// 定时把深链收件箱里的链接变成导航（打开窗口需要 `Window`，所以绕道窗口句柄）。
    fn poll_deep_links(&self, cx: &mut Context<Self>) {
        if !platform::IS_MOBILE {
            return;
        }
        let shell = cx.weak_entity();
        let window = self.window;
        cx.spawn(async move |_this, cx| {
            loop {
                cx.background_executor().timer(LINK_POLL_INTERVAL).await;
                let Some(link) =
                    platform::take_pending_link().and_then(|link| platform::parse_deep_link(&link))
                else {
                    continue;
                };
                cx.update(|cx: &mut App| {
                    let _ = window.update(cx, |_, window, cx| {
                        let _ = shell.update(cx, |shell, cx| {
                            shell.handle_nav(
                                Nav::Replace(Route::AddPeer {
                                    prefill: Some(link),
                                }),
                                window,
                                cx,
                            );
                        });
                    });
                });
            }
        })
        .detach();
    }

    fn handle_nav(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        match nav {
            Nav::Push(route) => self.push(route, window, cx),
            Nav::Pop => self.pop(cx),
            Nav::Replace(route) => {
                if self.stack.len() > 1 {
                    self.stack.pop();
                }
                self.push(route, window, cx);
            }
            Nav::Toast { level, message } => {
                self.app.update(cx, |app, cx| app.toast(level, message, cx));
            }
        }
    }

    fn push(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        let app = self.app.clone();
        let screen = match &route {
            Route::AddPeer { prefill } => Screen::AddPeer(
                cx.new(|cx| AddPeerView::new(app.clone(), prefill.clone(), window, cx)),
            ),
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
        self.stack.push(screen);
        self.track_top(window, cx);
        platform::hide_keyboard();
        cx.notify();
    }

    fn pop(&mut self, cx: &mut Context<Self>) {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
        platform::hide_keyboard();
        cx.notify();
    }

    /// 系统返回键（Android 返回键 → `escape` 击键）：见 [`decide_back_action`]。
    fn handle_back(&mut self, cx: &mut Context<Self>) {
        match decide_back_action(platform::keyboard_height(), self.stack.len()) {
            BackAction::HideKeyboard => {
                platform::hide_keyboard();
                cx.notify();
            }
            BackAction::Pop => self.pop(cx),
            BackAction::Background => {
                // 已在根屏：按系统惯例退到后台（不杀进程，回前台时走可见性刷新）。
                platform::move_task_to_back();
            }
        }
    }

    /// 回到前台时刷新栈顶屏幕的数据（会话快照 / 设备摘要与列表）。
    fn refresh_top(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some(last) = self.last_auto_refresh {
            if now.duration_since(last) < AUTO_REFRESH_MIN_INTERVAL {
                return;
            }
        }
        self.last_auto_refresh = Some(now);
        match self.stack.last() {
            Some(Screen::Chat(chat)) => chat.update(cx, |chat, cx| chat.refresh(cx)),
            Some(Screen::PeerDetail(detail)) => detail.update(cx, |detail, cx| detail.refresh(cx)),
            _ => {}
        }
    }
}

impl Render for AppShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (safe_top, safe_bottom) = platform::safe_area();
        let theme = cx.theme().clone();
        let title = self.stack.last().map(Screen::title).unwrap_or_default();
        let can_back = self.stack.len() > 1;
        div()
            .id("app-shell")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            // 系统返回键（gpui-mobile 把 Android 的 KEYCODE_BACK 映射为 escape）：
            // 收起软键盘 → 退一级导航 → 根屏退到后台。输入框与弹出层自身不消费 escape，
            // 事件会沿焦点路径冒泡到这里。
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.handle_back(cx);
                }
            }))
            .when(safe_top > 0.0, |d| {
                d.child(div().w_full().flex_none().h(px(safe_top)))
            })
            .child(
                div()
                    .w_full()
                    .h_11()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .when(can_back, |d| {
                        d.child(
                            Button::new("nav-back")
                                .ghost()
                                .small()
                                .icon(IconName::ArrowLeft)
                                .accessibility_label("返回")
                                .on_click(cx.listener(|this, _, _, cx| this.pop(cx))),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_base()
                            .font_semibold()
                            .truncate()
                            .child(title),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .children(self.stack.last().map(Screen::view)),
            )
            .when(safe_bottom > 0.0, |d| {
                d.child(div().w_full().flex_none().h(px(safe_bottom)))
            })
            .child(self.render_toasts(&theme, cx))
    }
}

impl AppShell {
    /// 轻提示浮层：贴底显示，自动消失（见 `AppState::toast`）。
    fn render_toasts(
        &self,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let toasts = self.app.read(cx).toasts.clone();
        div()
            .absolute()
            .bottom_6()
            .left_4()
            .right_4()
            .flex()
            .flex_col()
            .gap_2()
            .children(toasts.iter().map(|toast| toast_view(toast, theme)))
            .into_any_element()
    }
}

fn toast_view(toast: &Toast, theme: &gpui_kit::component::Theme) -> AnyElement {
    let (color, text, icon) = match toast.level {
        ToastLevel::Info => (theme.info, "信息", IconName::Info),
        ToastLevel::Success => (theme.success, "成功", IconName::CircleCheck),
        ToastLevel::Error => (theme.danger, "出错", IconName::CircleAlert),
    };
    div()
        .w_full()
        .flex()
        .items_start()
        .gap_2()
        .p_3()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(color)
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .shadow_md()
        .child(Icon::new(icon).small().text_color(color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(color)
                        .child(text),
                )
                .child(div().text_sm().child(toast.message.clone())),
        )
        .into_any_element()
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
