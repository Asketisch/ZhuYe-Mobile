//! Android 入口：`android-activity` 在独立原生线程上调用 `android_main`。
//!
//! 宿主是 `dev.gpui.mobile.GpuiActivity`（继承 `NativeActivity`，工程见 `platform/android`）；原生库加载后由
//! `ANativeActivity_onCreate`（gpui-mobile）回调到这里。窗口不在这里创建：系统在原生表面就绪后投递
//! `InitWindow`，`Application::run` 的回调届时才执行。

use gpui::{App, Application};

/// 由 `android-activity` 调用；直到应用退出才返回。
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    use gpui_mobile::android::jni;

    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("zhuye-mobile"),
    );
    jni::install_panic_hook();
    log::info!("android_main: 进入");

    let _platform = jni::init_platform(&app);
    let Some(shared) = jni::shared_platform() else {
        log::error!("init_platform 之后仍拿不到共享平台句柄，放弃启动");
        return;
    };

    // `run` 驱动原生事件循环并一直阻塞；`Application` 因此在整个生命周期内都留在栈上，
    // GPUI 各回调持有的弱引用不会失效。
    Application::with_platform(shared.into_rc())
        .with_assets(crate::platform::assets())
        .run(|cx: &mut App| crate::app::open_main_window(cx));
    log::info!("android_main: 事件循环已退出");
}
