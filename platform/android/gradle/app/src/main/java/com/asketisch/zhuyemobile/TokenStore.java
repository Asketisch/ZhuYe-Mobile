package com.asketisch.zhuyemobile;

import android.app.Activity;
import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import android.util.Log;

import java.nio.charset.StandardCharsets;
import java.security.KeyStore;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * Android Keystore（AES-256-GCM）口令加密存储。
 *
 * <p>主密钥由系统 Keystore 托管且不可导出，密文与 IV 存入 MODE_PRIVATE SharedPreferences
 * （清单已设 allowBackup=false），重启 App 后自动恢复鉴权无需重复扫码。
 */
public final class TokenStore {

    private static final String TAG = "zhuye-token";
    private static final String KEYSTORE_PROVIDER = "AndroidKeyStore";
    private static final String KEY_ALIAS = "zhuye_peer_token_key_v1";
    private static final String PREFS_NAME = "zhuye_peer_tokens";
    private static final String TRANSFORMATION = "AES/GCM/NoPadding";
    private static final int GCM_TAG_BITS = 128;

    private TokenStore() {
    }

    /**
     * 读取并解密设备口令。
     *
     * <p>返回值约定：{@code null} 表示尚未保存；{@code "OK:<明文>"} 表示成功；
     * {@code "ERR:<原因>"} 表示本地密文损坏或解密失败（保留原条目，引导用户重新输入/扫码）。
     */
    public static synchronized String get(Activity activity, String peerId) {
        if (activity == null || peerId == null || peerId.isEmpty()) {
            return null;
        }
        SharedPreferences prefs = prefs(activity);
        String encoded = prefs.getString(peerId, null);
        if (encoded == null || encoded.isEmpty()) {
            return null;
        }
        int sep = encoded.indexOf(':');
        if (sep <= 0 || sep >= encoded.length() - 1) {
            Log.w(TAG, "设备口令密文格式异常，保留原条目等待用户重设");
            return "ERR:密文格式异常";
        }
        try {
            byte[] iv = Base64.decode(encoded.substring(0, sep), Base64.NO_WRAP);
            byte[] cipherText = Base64.decode(encoded.substring(sep + 1), Base64.NO_WRAP);
            Cipher cipher = Cipher.getInstance(TRANSFORMATION);
            cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), new GCMParameterSpec(GCM_TAG_BITS, iv));
            byte[] plain = cipher.doFinal(cipherText);
            return "OK:" + new String(plain, StandardCharsets.UTF_8);
        } catch (Exception e) {
            Log.w(TAG, "解密设备口令失败，保留损坏条目等待用户重设", e);
            return "ERR:Keystore 解密失败（密钥可能已失效）";
        }
    }

    public static synchronized boolean put(Activity activity, String peerId, String token) {
        if (activity == null || peerId == null || peerId.isEmpty() || token == null) {
            return false;
        }
        try {
            Cipher cipher = Cipher.getInstance(TRANSFORMATION);
            cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey());
            byte[] iv = cipher.getIV();
            byte[] encrypted = cipher.doFinal(token.getBytes(StandardCharsets.UTF_8));
            String combined = Base64.encodeToString(iv, Base64.NO_WRAP)
                    + ":"
                    + Base64.encodeToString(encrypted, Base64.NO_WRAP);
            return prefs(activity).edit().putString(peerId, combined).commit();
        } catch (Exception e) {
            Log.w(TAG, "加密保存设备口令失败", e);
            return false;
        }
    }

    public static synchronized boolean delete(Activity activity, String peerId) {
        if (activity == null || peerId == null || peerId.isEmpty()) {
            return true;
        }
        return prefs(activity).edit().remove(peerId).commit();
    }

    private static SharedPreferences prefs(Activity activity) {
        return activity.getApplicationContext().getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
    }

    private static SecretKey getOrCreateKey() throws Exception {
        KeyStore ks = KeyStore.getInstance(KEYSTORE_PROVIDER);
        ks.load(null);
        KeyStore.Entry entry = ks.getEntry(KEY_ALIAS, null);
        if (entry instanceof KeyStore.SecretKeyEntry) {
            return ((KeyStore.SecretKeyEntry) entry).getSecretKey();
        }
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE_PROVIDER);
        KeyGenParameterSpec spec = new KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build();
        generator.init(spec);
        return generator.generateKey();
    }
}
