//! Android 入口与 JNI 桥接：`android_main`、相机扫码与 Keystore 口令存储。
//!
//! 宿主是 `dev.gpui.mobile.GpuiActivity`（继承 `NativeActivity`，工程见 `platform/android`）；
//! 扫码与口令加密由独立 Java 类 `QrScannerActivity` / `TokenStore` 承接，不修改 `gpui-mobile`。

use std::mem::ManuallyDrop;

use gpui::{App, Application};

use super::scan::{ScanResult, push_scan_result};

const QR_SCANNER_CLASS: &str = "com.asketisch.zhuyemobile.QrScannerActivity";
const TOKEN_STORE_CLASS: &str = "com.asketisch.zhuyemobile.TokenStore";

/// 由 `android-activity` 调用；直到应用退出才返回。
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    // 注意不要 `use gpui_mobile::android::jni;`：那会遮蔽 `jni` crate 本体。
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

/// 启动 `QrScannerActivity`。
pub(crate) fn start_qr_scan() -> Result<(), String> {
    gpui_mobile::android::jni::with_env(|env| {
        let activity = gpui_mobile::android::jni::activity(env)?;
        let cls = gpui_mobile::android::jni::find_app_class(env, QR_SCANNER_CLASS)?;
        env.call_static_method(
            &cls,
            jni::jni_str!("launch"),
            jni::jni_sig!("(Landroid/app/Activity;)V"),
            &[jni::JValue::Object(&activity)],
        )
        .map_err(|e| {
            env.exception_clear();
            format!("启动扫码页面失败：{e}")
        })?;
        Ok(())
    })
}

/// `QrScannerActivity` 的 JNI 回调：`status` 为 0=成功、1=取消、2=失败。
///
/// # Safety
/// 仅由 JVM 在有效 JNI 线程上调用。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_com_asketisch_zhuyemobile_QrScannerActivity_nativeOnQrResult(
    _env: *mut std::ffi::c_void,
    _class: *mut std::ffi::c_void,
    status: jni::sys::jint,
    text: *mut std::ffi::c_void,
) {
    let raw_text = text as jni::sys::jobject;
    let payload = if raw_text.is_null() {
        String::new()
    } else {
        gpui_mobile::android::jni::with_env(|env| {
            // 参数 local ref 归调用帧所有，用 ManuallyDrop 避免提前 DeleteLocalRef。
            let obj = ManuallyDrop::new(unsafe { jni::objects::JObject::from_raw(env, raw_text) });
            Ok(gpui_mobile::android::jni::get_string(env, &obj))
        })
        .unwrap_or_default()
    };
    let result = match status {
        0 if !payload.is_empty() => ScanResult::Code(payload),
        1 => ScanResult::Cancelled,
        _ => ScanResult::Error(if payload.is_empty() {
            "扫码失败，请重试".into()
        } else {
            payload
        }),
    };
    push_scan_result(result);
}

/// 从 Android Keystore 加密存储读取指定设备口令。
pub(crate) fn token_load(peer_id: &str) -> Result<Option<String>, String> {
    gpui_mobile::android::jni::with_env(|env| {
        let activity = gpui_mobile::android::jni::activity(env)?;
        let cls = gpui_mobile::android::jni::find_app_class(env, TOKEN_STORE_CLASS)?;
        let key = env.new_string(peer_id).map_err(|e| {
            env.exception_clear();
            format!("构造设备标识失败：{e}")
        })?;
        let obj = env
            .call_static_method(
                &cls,
                jni::jni_str!("get"),
                jni::jni_sig!("(Landroid/app/Activity;Ljava/lang/String;)Ljava/lang/String;"),
                &[jni::JValue::Object(&activity), jni::JValue::Object(&key)],
            )
            .and_then(|v| v.l())
            .map_err(|e| {
                env.exception_clear();
                format!("读取 Keystore 口令失败：{e}")
            })?;
        if obj.is_null() {
            return Ok(None);
        }
        let raw = gpui_mobile::android::jni::get_string(env, &obj);
        if let Some(err) = raw.strip_prefix("ERR:") {
            return Err(err.to_owned());
        }
        let value = raw.strip_prefix("OK:").unwrap_or(&raw);
        Ok((!value.is_empty()).then_some(value.to_owned()))
    })
}

/// 将指定设备口令写入 Android Keystore 加密存储。
pub(crate) fn token_save(peer_id: &str, token: &str) -> Result<(), String> {
    gpui_mobile::android::jni::with_env(|env| {
        let activity = gpui_mobile::android::jni::activity(env)?;
        let cls = gpui_mobile::android::jni::find_app_class(env, TOKEN_STORE_CLASS)?;
        let key = env.new_string(peer_id).map_err(|e| {
            env.exception_clear();
            format!("构造设备标识失败：{e}")
        })?;
        let val = env.new_string(token).map_err(|e| {
            env.exception_clear();
            format!("构造口令字符串失败：{e}")
        })?;
        let ok = env
            .call_static_method(
                &cls,
                jni::jni_str!("put"),
                jni::jni_sig!("(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)Z"),
                &[
                    jni::JValue::Object(&activity),
                    jni::JValue::Object(&key),
                    jni::JValue::Object(&val),
                ],
            )
            .and_then(|v| v.z())
            .map_err(|e| {
                env.exception_clear();
                format!("写入 Keystore 口令失败：{e}")
            })?;
        if ok {
            Ok(())
        } else {
            Err("写入 Keystore 口令失败".into())
        }
    })
}

/// 从 Android Keystore 加密存储删除指定设备口令。
pub(crate) fn token_delete(peer_id: &str) -> Result<(), String> {
    gpui_mobile::android::jni::with_env(|env| {
        let activity = gpui_mobile::android::jni::activity(env)?;
        let cls = gpui_mobile::android::jni::find_app_class(env, TOKEN_STORE_CLASS)?;
        let key = env.new_string(peer_id).map_err(|e| {
            env.exception_clear();
            format!("构造设备标识失败：{e}")
        })?;
        let ok = env
            .call_static_method(
                &cls,
                jni::jni_str!("delete"),
                jni::jni_sig!("(Landroid/app/Activity;Ljava/lang/String;)Z"),
                &[jni::JValue::Object(&activity), jni::JValue::Object(&key)],
            )
            .and_then(|v| v.z())
            .map_err(|e| {
                env.exception_clear();
                format!("删除 Keystore 口令失败：{e}")
            })?;
        if ok {
            Ok(())
        } else {
            Err("删除 Keystore 口令失败".into())
        }
    })
}
