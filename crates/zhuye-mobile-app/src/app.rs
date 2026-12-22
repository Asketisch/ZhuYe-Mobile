//! iOS / Android 与 macOS 开发预览共用的启动流程（发布平台只有 iOS / Android）。
//!
//! 各平台入口先建立 `Application` 并注册图标资源，再把 `&mut App` 交给这里：
//! 初始化 GPUI Kit、切到深色主题、装上 HTTP 客户端（仅用于 markdown 里的远程图片）、
//! 调整系统栏配色，最后打开主窗口。

use gpui::{App, prelude::*};
use gpui_kit::component::{Root, Theme, ThemeMode};

use crate::platform;
use crate::ui::shell::AppShell;

/// 初始化 Kit、主题与 HTTP 客户端，并打开主窗口。
///
/// 移动端窗口为全屏；桌面预览为手机尺寸窗口（见 [`platform::window_options`]）。
/// 调用方负责在此之前注册图标资源（见各平台入口）。
pub fn open_main_window(cx: &mut App) {
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    platform::install_http_client(cx);
    platform::apply_system_chrome(cx);

    // `open_window` 返回的 `Task` 一旦被丢弃就会取消开窗，所以交给一个 spawned task 等结果。
    let opened = cx.open_window(platform::window_options(), |window, cx| {
        let shell = cx.new(|cx| AppShell::new(window, cx));
        cx.new(|cx| Root::new(shell, window, cx))
    });
    cx.spawn(async move |_cx| match opened.await {
        Ok(_) => log::info!("主窗口已打开"),
        Err(e) => log::error!("打开主窗口失败：{e}"),
    })
    .detach();
    cx.activate(true);
}
