//! iOS 入口与原生桥接：启动回调、相机扫码与 Keychain 口令存储。
//!
//! 宿主（`platform/ios/App.swift`）先登记扫码启动器与 Keychain 回调，再调用
//! `zhuye_ios_register_app` 与 `zhuye_ios_run` 启动 GPUI 运行循环。

use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Mutex;

use gpui::App;

use super::scan::{ScanResult, push_scan_result};

type QrLauncherFn = extern "C" fn();
type StrCallback = extern "C" fn(ctx: *mut c_void, utf8: *const c_char);
type TokenGetFn = extern "C" fn(account: *const c_char, cb: StrCallback, ctx: *mut c_void) -> i32;
type TokenSetFn = extern "C" fn(account: *const c_char, token: *const c_char) -> i32;
type TokenDelFn = extern "C" fn(account: *const c_char) -> i32;

#[derive(Clone, Copy)]
struct TokenStoreFns {
    get: TokenGetFn,
    set: TokenSetFn,
    del: TokenDelFn,
}

static QR_LAUNCHER: Mutex<Option<QrLauncherFn>> = Mutex::new(None);
static TOKEN_STORE: Mutex<Option<TokenStoreFns>> = Mutex::new(None);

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

/// 由 Swift 宿主注册扫码页面弹出入口。
#[unsafe(no_mangle)]
pub extern "C" fn zhuye_ios_register_qr_launcher(launcher: QrLauncherFn) {
    *QR_LAUNCHER.lock().unwrap_or_else(|e| e.into_inner()) = Some(launcher);
}

/// 由 Swift 宿主注册 Keychain 读写删回调。
#[unsafe(no_mangle)]
pub extern "C" fn zhuye_ios_register_token_store(
    get: TokenGetFn,
    set: TokenSetFn,
    del: TokenDelFn,
) {
    *TOKEN_STORE.lock().unwrap_or_else(|e| e.into_inner()) = Some(TokenStoreFns { get, set, del });
}

/// Swift 扫码成功回调。
///
/// # Safety
/// `utf8` 须为有效的以 NUL 结尾的 UTF-8 C 字符串指针（或空指针）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zhuye_ios_on_qr_code(utf8: *const c_char) {
    let text = unsafe { c_str_to_string(utf8) };
    if text.is_empty() {
        push_scan_result(ScanResult::Error("未识别到有效的二维码内容".into()));
    } else {
        push_scan_result(ScanResult::Code(text));
    }
}

/// Swift 扫码失败回调。
///
/// # Safety
/// `utf8` 须为有效的以 NUL 结尾的 UTF-8 C 字符串指针（或空指针）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zhuye_ios_on_qr_error(utf8: *const c_char) {
    let msg = unsafe { c_str_to_string(utf8) };
    push_scan_result(ScanResult::Error(if msg.is_empty() {
        "扫码失败，请重试".into()
    } else {
        msg
    }));
}

/// Swift 扫码取消回调。
#[unsafe(no_mangle)]
pub extern "C" fn zhuye_ios_on_qr_cancelled() {
    push_scan_result(ScanResult::Cancelled);
}

pub(crate) fn start_qr_scan() -> Result<(), String> {
    let launcher = *QR_LAUNCHER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(launch) = launcher else {
        return Err("扫码组件尚未初始化，请稍后重试".into());
    };
    launch();
    Ok(())
}

extern "C" fn capture_str(ctx: *mut c_void, utf8: *const c_char) {
    if ctx.is_null() {
        return;
    }
    let out = unsafe { &mut *(ctx as *mut Option<String>) };
    let text = unsafe { c_str_to_string(utf8) };
    if !text.is_empty() {
        *out = Some(text);
    }
}

pub(crate) fn token_load(peer_id: &str) -> Result<Option<String>, String> {
    let fns = token_fns()?;
    let account = c_string(peer_id)?;
    let mut slot: Option<String> = None;
    let code = (fns.get)(
        account.as_ptr(),
        capture_str,
        (&mut slot as *mut Option<String>).cast(),
    );
    match code {
        1 => Ok(slot),
        0 => Ok(None),
        _ => Err(format!("读取 Keychain 口令失败（错误码 {code}）")),
    }
}

pub(crate) fn token_save(peer_id: &str, token: &str) -> Result<(), String> {
    let fns = token_fns()?;
    let account = c_string(peer_id)?;
    let value = c_string(token)?;
    let code = (fns.set)(account.as_ptr(), value.as_ptr());
    if code == 0 {
        Ok(())
    } else {
        Err(format!("写入 Keychain 口令失败（错误码 {code}）"))
    }
}

pub(crate) fn token_delete(peer_id: &str) -> Result<(), String> {
    let fns = token_fns()?;
    let account = c_string(peer_id)?;
    let code = (fns.del)(account.as_ptr());
    if code == 0 {
        Ok(())
    } else {
        Err(format!("删除 Keychain 口令失败（错误码 {code}）"))
    }
}

fn token_fns() -> Result<TokenStoreFns, String> {
    (*TOKEN_STORE.lock().unwrap_or_else(|e| e.into_inner()))
        .ok_or_else(|| "Keychain 组件尚未初始化".to_string())
}

fn c_string(value: &str) -> Result<CString, String> {
    CString::new(value).map_err(|_| "凭据包含非法 NUL 字符".into())
}

unsafe fn c_str_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}
