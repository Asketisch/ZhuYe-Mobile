//! 平台差异封装：数据目录、安全区、键盘、剪贴板、深链、系统栏与图标资源。
//!
//! 桌面预览下这些能力要么是空操作，要么落到文件系统 / 系统命令，保证同一份界面代码能在 macOS 上迭代。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;

#[cfg(target_os = "android")]
use gpui::Hsla;
use gpui::{App, WindowBounds, WindowOptions, point, px, size};
#[cfg(target_os = "android")]
use gpui_kit::component::ActiveTheme;
use zhuye_mobile_core::RuntimeHandle;

#[cfg(target_os = "android")]
pub mod android;
mod http_client;
#[cfg(target_os = "ios")]
pub mod ios;
mod scan;
pub mod token_store;

pub use scan::{ScanResult, parse_scanned_pairing, start_qr_scan, take_pending_scan};

/// 是否运行在触屏移动端：决定回车是换行还是发送、是否弹出软键盘等交互细节。
pub const IS_MOBILE: bool = cfg!(any(target_os = "ios", target_os = "android"));

// 默认图标集不含扫码图标，仅额外嵌入 `ScanQrCode`，避免引入全量图标膨胀包体积。
gpui_kit::assets::icon_assets!(ExtraIcons, [ScanQrCode]);

/// 图标资源：默认 Lucide 图标集 + 扫码图标。
pub struct AppAssets {
    default: gpui_kit::assets::Assets,
}

impl gpui::AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        use gpui::AssetSource as _;
        if let Ok(Some(data)) = ExtraIcons.load(path) {
            return Ok(Some(data));
        }
        self.default.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        use gpui::AssetSource as _;
        let mut items = self.default.list(path)?;
        for extra in ExtraIcons.list(path)? {
            if !items.contains(&extra) {
                items.push(extra);
            }
        }
        Ok(items)
    }
}

pub fn assets() -> AppAssets {
    AppAssets {
        default: gpui_kit::assets::Assets::new(""),
    }
}

/// 主窗口参数：移动端全屏，桌面预览为手机尺寸。
pub fn window_options() -> WindowOptions {
    if IS_MOBILE {
        return WindowOptions {
            window_bounds: None,
            ..Default::default()
        };
    }
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(gpui::Bounds {
            origin: point(px(80.), px(60.)),
            size: size(px(412.), px(892.)),
        })),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some("ZhuYe Mobile".into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// 应用数据目录（存放 `peers.json`）。
pub fn data_dir() -> PathBuf {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        gpui_mobile::packages::path_provider::support_directory()
            .map(|dir| dir.join("zhuye-mobile"))
            .unwrap_or_else(|e| {
                log::error!("获取应用数据目录失败，临时回退到临时目录：{e}");
                std::env::temp_dir().join("zhuye-mobile")
            })
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        // 桌面预览：沿用系统惯例放在用户的 Application Support（macOS）或 ~/.local/share 下。
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
        let base = if cfg!(target_os = "macos") {
            format!("{home}/Library/Application Support")
        } else {
            format!("{home}/.local/share")
        };
        PathBuf::from(base).join("ZhuYe-Mobile")
    }
}

/// 顶部 / 底部需要避让的系统区域高度（逻辑像素）。
///
/// iOS 宿主把 GPUI 视图锚定在 `safeAreaLayoutGuide` 与 `keyboardLayoutGuide` 之内，由 UIKit 完成避让；
/// Android 的窗口绘制在状态栏之后，这里读取平台上报的 insets；桌面为 0。每次布局都应重新读取。
pub fn safe_area() -> (f32, f32) {
    #[cfg(target_os = "android")]
    {
        use gpui_mobile::android::jni;
        return jni::platform()
            .and_then(|platform| platform.primary_window())
            .map(|window| {
                let insets = window.safe_area_insets_logical();
                (insets.top, insets.bottom)
            })
            .unwrap_or((0.0, 0.0));
    }
    #[cfg(not(target_os = "android"))]
    {
        (0.0, 0.0)
    }
}

pub fn show_keyboard() {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        gpui_mobile::show_keyboard();
    }
}

pub fn hide_keyboard() {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        gpui_mobile::hide_keyboard();
    }
}

/// 当前软键盘高度（逻辑像素）；桌面预览恒为 0。
pub fn keyboard_height() -> f32 {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        gpui_mobile::keyboard_height()
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        0.0
    }
}

/// 把应用退到后台（Android 的 `moveTaskToBack`，等价于按 Home，不杀进程）。
/// 系统返回键在根屏（设备列表）按下时调用；其余平台为空操作。
pub fn move_task_to_back() {
    #[cfg(target_os = "android")]
    {
        // 注意不要 `use gpui_mobile::android::jni;`：那会把 gpui-mobile 的 jni 模块
        // 引入作用域并遮蔽 jni crate 本体，导致 `jni::jni_str!` 等路径失效。
        let result = gpui_mobile::android::jni::with_env(|env| {
            let activity = gpui_mobile::android::jni::activity(env)?;
            env.call_method(
                &activity,
                jni::jni_str!("moveTaskToBack"),
                jni::jni_sig!("(Z)Z"),
                &[jni::JValue::Bool(true)],
            )
            .and_then(|v| v.z())
            .map(|ok| {
                if !ok {
                    log::debug!("moveTaskToBack 返回 false");
                }
            })
            .map_err(|e| {
                env.exception_clear();
                format!("moveTaskToBack 调用失败：{e}")
            })
        });
        if let Err(e) = result {
            log::warn!("退到后台失败：{e}");
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        log::debug!("已在根屏：非 Android 平台没有系统返回行为");
    }
}

/// 把状态栏 / 导航栏调成深色主题的表面色（浅色图标）。
pub fn apply_system_chrome(cx: &App) {
    #[cfg(target_os = "android")]
    {
        let surface = argb(cx.theme().background);
        gpui_mobile::set_system_chrome(&gpui_mobile::SystemChromeStyle {
            status_bar_color: Some(surface),
            status_bar_style: gpui_mobile::StatusBarContentStyle::Light,
            navigation_bar_color: Some(surface),
        });
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = cx;
    }
}

/// 给 GPUI 的图片加载装上仅使用内置 Mozilla 根证书的 reqwest 客户端，
/// 与核心数据通道共用同一个 tokio 运行时，不关闭证书校验、不走系统代理。
pub fn install_http_client(runtime: RuntimeHandle, cx: &mut App) {
    http_client::install(runtime, cx);
}

/// 写入系统剪贴板。
pub fn clipboard_write(text: &str) -> Result<(), String> {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        gpui_mobile::packages::clipboard::set_text(text).map_err(|e| {
            log::warn!("写入剪贴板失败：{e}");
            "写入剪贴板失败".to_string()
        })
    }
    #[cfg(target_os = "macos")]
    {
        use std::io::Write as _;
        let mut child = std::process::Command::new("pbcopy")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("启动 pbcopy 失败：{e}"))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "无法打开 pbcopy 标准输入".to_string())?;
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("写入剪贴板失败：{e}"))?;
        drop(stdin);
        let status = child.wait().map_err(|e| format!("pbcopy 退出异常：{e}"))?;
        if !status.success() {
            return Err("写入剪贴板失败".into());
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "ios", target_os = "android", target_os = "macos")))]
    {
        Err("当前平台不支持写入剪贴板".into())
    }
}

/// 读取系统剪贴板；为空或不可用时返回 `None`。
pub fn clipboard_read() -> Option<String> {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        gpui_mobile::packages::clipboard::get_text().ok().flatten()
    }
    #[cfg(target_os = "macos")]
    {
        let text = std::process::Command::new("pbpaste")
            .output()
            .ok()
            .filter(|out| out.status.success())?
            .stdout;
        let text = String::from_utf8_lossy(&text).trim().to_owned();
        (!text.is_empty()).then_some(text)
    }
    #[cfg(not(any(target_os = "ios", target_os = "android", target_os = "macos")))]
    {
        None
    }
}

/// 深链收件箱：平台回调可能来自任意线程，只能把 URL 放进队列，由界面线程定时取走
/// （GPUI 的 `AsyncApp` 基于 `Rc`，不能跨线程传递）。
static PENDING_LINKS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// 登记深链处理，并返回启动时携带的那条深链（如 `zhuye://add?url=…`）。
pub fn init_deep_links() -> Option<String> {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        // 先注册回调再读取启动深链，避免两者窗口期内的深链丢失。
        gpui_mobile::packages::deeplink::set_deep_link_handler(|url| {
            let mut queue = PENDING_LINKS.lock().unwrap_or_else(|e| e.into_inner());
            if queue.len() < 16 {
                queue.push_back(url.to_owned());
            }
        });
        gpui_mobile::packages::deeplink::get_initial_link()
            .inspect_err(|e| log::warn!("读取启动深链失败：{e}"))
            .ok()
            .flatten()
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        None
    }
}

/// 取走最早一条尚未处理的深链。
pub fn take_pending_link() -> Option<String> {
    PENDING_LINKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pop_front()
}

/// 把 `Hsla` 转成 Android 系统栏用的 ARGB 整数。
#[cfg(target_os = "android")]
fn argb(color: Hsla) -> u32 {
    let rgba: gpui::Rgba = color.into();
    let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (channel(rgba.a) << 24) | (channel(rgba.r) << 16) | (channel(rgba.g) << 8) | channel(rgba.b)
}

/// 解析 `zhuye://add?url=<已编码的配对链接>`；空值、超长或非法形态返回 `None`。
pub fn parse_deep_link(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.len() > 2048 || trimmed.chars().any(char::is_control) {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "zhuye" {
        return None;
    }
    match parsed.host_str() {
        Some("add") => parsed
            .query_pairs()
            .filter(|(key, _)| key == "url")
            .map(|(_, value)| value.trim().to_owned())
            .find(|v| !v.is_empty() && v.len() <= 2048 && !v.chars().any(char::is_control)),
        _ => None,
    }
}

/// 桌面预览的启动种子（环境变量）：不靠手工点击就能直达某一屏，便于端到端验证。
///
/// - `ZHUYE_MOBILE_PEER`：配对链接。设置后启动时写入设备清单（地址相同的旧记录会被更新）。
/// - `ZHUYE_MOBILE_OPEN`：`peer` / `chat:<会话 id>` / `files[:<路径>]` / `file:<路径>` / `search` / `git` / `terminal`。
/// - `ZHUYE_MOBILE_SEND`：打开会话后自动发送的消息文本（验证流式回合）。
/// - `ZHUYE_MOBILE_SEARCH`：打开搜索页后自动执行的关键词。
/// - `ZHUYE_MOBILE_WORKSPACE`：工作区路径，默认 `/mock/project`（配合 `mock_sidecar` 示例）。
#[cfg(any(not(any(target_os = "ios", target_os = "android")), test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seed {
    pub peer: Option<String>,
    pub open: Option<String>,
    pub send: Option<String>,
    pub search: Option<String>,
    pub workspace: String,
}

#[cfg(any(not(any(target_os = "ios", target_os = "android")), test))]
pub fn seed() -> Option<Seed> {
    if IS_MOBILE {
        return None;
    }
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let seed = Seed {
        peer: var("ZHUYE_MOBILE_PEER"),
        open: var("ZHUYE_MOBILE_OPEN"),
        send: var("ZHUYE_MOBILE_SEND"),
        search: var("ZHUYE_MOBILE_SEARCH"),
        workspace: var("ZHUYE_MOBILE_WORKSPACE").unwrap_or_else(|| "/mock/project".into()),
    };
    (seed.peer.is_some() || seed.open.is_some()).then_some(seed)
}

/// 把 `ZHUYE_MOBILE_OPEN` 的取值翻译成路由；没有设备或取值无法识别时返回 `None`。
#[cfg(any(not(any(target_os = "ios", target_os = "android")), test))]
pub fn seed_route(seed: &Seed, peer_id: &str) -> Option<crate::state::Route> {
    use crate::state::{ChatTarget, Route};
    if peer_id.is_empty() {
        return None;
    }
    let (screen, arg) = seed
        .open
        .as_deref()?
        .split_once(':')
        .unwrap_or((seed.open.as_deref()?, ""));
    let peer_id = peer_id.to_owned();
    let workspace = seed.workspace.clone();
    Some(match screen {
        "peer" => Route::PeerDetail { peer_id },
        "chat" if !arg.trim().is_empty() => Route::Chat {
            peer_id,
            chat: ChatTarget::History {
                workspace: Some(workspace),
                session_id: arg.trim().to_owned(),
                title: None,
            },
        },
        "files" => Route::Files {
            peer_id,
            workspace,
            path: (!arg.is_empty()).then(|| arg.to_owned()),
        },
        "file" if !arg.trim().is_empty() => Route::File {
            peer_id,
            workspace,
            path: arg.trim().to_owned(),
        },
        "search" => Route::Search { peer_id, workspace },
        "git" => Route::Git { peer_id, workspace },
        "terminal" => Route::Terminal { peer_id, workspace },
        _ => return None,
    })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
