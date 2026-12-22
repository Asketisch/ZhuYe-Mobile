//! iOS 入口：宿主（`platform/ios/App.swift`）先调用 `zhuye_ios_register_app` 登记启动回调，
//! 再调用 `zhuye_ios_run` 启动 GPUI 运行循环。
//!
//! 运行循环由 UIKit 驱动，`zhuye_ios_run` 会立即返回；主窗口的创建发生在回调里。

use gpui::App;

/// 登记启动回调并注册图标资源；须在 [`zhuye_ios_run`] 之前、在主线程调用。
#[unsafe(no_mangle)]
pub extern "C" fn zhuye_ios_register_app() {
    std::panic::set_hook(Box::new(|info| eprintln!("zhuye-mobile panic: {info}")));
    gpui_mobile::ios::ffi::set_app_callback_with_assets(
        crate::platform::assets(),
        Box::new(|cx: &mut App| crate::app::open_main_window(cx)),
    );
}

/// 启动 GPUI 运行循环（不阻塞）。
#[unsafe(no_mangle)]
pub extern "C" fn zhuye_ios_run() {
    gpui_mobile::ios::ffi::run_app();
}
