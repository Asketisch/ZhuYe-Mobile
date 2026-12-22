//! 相机扫码桥接：启动原生扫码页、跨线程结果收件箱与扫码内容校验。
//!
//! 平台回调可能来自任意线程，因此仅把 [`ScanResult`] 推入互斥队列，
//! 由界面线程（`ui::shell::AppShell`）在轮询与回到前台时取走。

use std::collections::VecDeque;
use std::sync::Mutex;

use zhuye_mobile_core::pairing::parse_pairing_input;

/// 扫码结果收件箱上限，防止异常高频回调堆积。
#[cfg(any(target_os = "ios", target_os = "android", test))]
const MAX_PENDING_SCANS: usize = 4;
/// 允许的最长二维码内容字节数（与深链上限保持一致）。
const MAX_SCAN_LEN: usize = 2048;

/// 原生扫码页返回的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanResult {
    Code(String),
    Cancelled,
    Error(String),
}

static PENDING_SCAN_RESULTS: Mutex<VecDeque<ScanResult>> = Mutex::new(VecDeque::new());

/// 启动原生相机扫码页；非移动端返回友好中文提示。
pub fn start_qr_scan() -> Result<(), String> {
    #[cfg(target_os = "ios")]
    {
        super::ios::start_qr_scan()
    }
    #[cfg(target_os = "android")]
    {
        super::android::start_qr_scan()
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        Err("当前平台不支持相机扫码，请粘贴配对链接或手动填写".into())
    }
}

/// 将原生层产出的扫码结果放入收件箱（可从任意线程调用）。
#[cfg(any(target_os = "ios", target_os = "android", test))]
pub(crate) fn push_scan_result(result: ScanResult) {
    let mut queue = PENDING_SCAN_RESULTS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if queue.len() >= MAX_PENDING_SCANS {
        queue.pop_front();
    }
    queue.push_back(result);
}

/// 取走最早一条尚未处理的扫码结果。
pub fn take_pending_scan() -> Option<ScanResult> {
    PENDING_SCAN_RESULTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pop_front()
}

/// 校验并归一扫码得到的配对文本，返回可预填进「添加设备」页的链接。
///
/// 支持桌面端二维码链接 `http(s)://host:port/mobile[?token=...]`、裸地址以及
/// `zhuye://add?url=<已编码的配对链接>` 深链形态。
pub fn parse_scanned_pairing(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("未识别到有效的二维码内容".into());
    }
    if trimmed.len() > MAX_SCAN_LEN || trimmed.chars().any(char::is_control) {
        return Err("二维码内容过长或包含非法字符".into());
    }
    let candidate = if trimmed
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("zhuye://"))
    {
        super::parse_deep_link(trimmed)
            .ok_or_else(|| "二维码不是有效的 ZhuYe 配对深链".to_string())?
    } else {
        trimmed.to_owned()
    };
    parse_pairing_input(&candidate)
        .map(|_| candidate)
        .map_err(|_| "二维码不是有效的 ZhuYe 配对链接".to_string())
}
