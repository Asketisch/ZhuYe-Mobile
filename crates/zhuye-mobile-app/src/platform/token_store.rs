//! 访问口令安全存储：iOS Keychain / Android Keystore（AES-GCM）。
//!
//! 非移动端预览继续把口令存于 `0o600` 的 `peers.json`，不走系统密钥库。

/// 当前平台是否启用了系统密钥库（Keychain / Keystore）。
pub fn is_secure_backed() -> bool {
    cfg!(any(target_os = "ios", target_os = "android"))
}

/// 读取指定设备的已保存口令；不存在返回 `Ok(None)`。
pub fn load_token(peer_id: &str) -> Result<Option<String>, String> {
    #[cfg(target_os = "ios")]
    {
        super::ios::token_load(peer_id)
    }
    #[cfg(target_os = "android")]
    {
        super::android::token_load(peer_id)
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        let _ = peer_id;
        Ok(None)
    }
}

/// 写入或覆盖指定设备的口令。
pub fn save_token(peer_id: &str, token: &str) -> Result<(), String> {
    #[cfg(target_os = "ios")]
    {
        super::ios::token_save(peer_id, token)
    }
    #[cfg(target_os = "android")]
    {
        super::android::token_save(peer_id, token)
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        let _ = (peer_id, token);
        Err("当前平台未启用系统密钥库".into())
    }
}

/// 删除指定设备的口令（不存在视为成功）。
pub fn delete_token(peer_id: &str) -> Result<(), String> {
    #[cfg(target_os = "ios")]
    {
        super::ios::token_delete(peer_id)
    }
    #[cfg(target_os = "android")]
    {
        super::android::token_delete(peer_id)
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        let _ = peer_id;
        Ok(())
    }
}
