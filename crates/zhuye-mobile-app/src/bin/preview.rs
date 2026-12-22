//! macOS 预览入口：手机尺寸窗口，供本机快速迭代与端到端验证。
//!
//! 界面代码与 iOS / Android 完全一致，只有平台层不同。日志走 stderr：自家 crate 记到 Debug，
//! 依赖只记 Warn 以上，避免 GPUI 的逐帧日志刷屏。

use gpui::App;

struct StderrLogger;

static LOGGER: StderrLogger = StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        let own = metadata.target().starts_with("zhuye");
        let limit = if own {
            log::LevelFilter::Debug
        } else {
            log::LevelFilter::Warn
        };
        metadata.level() <= limit && metadata.level() <= log::max_level()
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

fn main() {
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Debug));
    log::info!("zhuye-mobile-preview {} 启动", zhuye_mobile_app::version());

    gpui_kit::application()
        .with_assets(zhuye_mobile_app::platform::assets())
        .run(|cx: &mut App| zhuye_mobile_app::app::open_main_window(cx));
}
