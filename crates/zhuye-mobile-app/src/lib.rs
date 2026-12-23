//! 烛夜移动端应用层：GPUI 界面、应用状态与平台入口（发布平台为 iOS / Android）。
//!
//! 结构：
//! - [`app`]：各平台共用的启动流程（初始化 Kit、主题、HTTP 客户端、主窗口）；
//! - [`platform`]：各平台的目录、安全区、键盘、剪贴板、深链、系统栏与图标资源差异；
//! - [`state`]：界面背后的实体（设备清单、导航路由）与异步辅助；
//! - [`ui`]：导航壳与各屏幕视图。
//!
//! 入口：Android 由 `android-activity` 调用 [`platform::android`] 里的 `android_main`；iOS 宿主
//! （`platform/ios`）调用 `zhuye_ios_register_app` 与 `zhuye_ios_run`；macOS 只有开发预览
//! `src/bin/preview.rs`（用于本机迭代与测试，**不是发布平台**）。

pub mod app;
pub mod platform;
pub mod state;
pub mod theme;
pub mod ui;

/// 当前应用版本（与 Cargo 包版本一致）。
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
