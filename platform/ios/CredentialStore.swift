// 系统 Keychain 口令存储：保护桌面端 Bearer Token，重启 App 自动恢复免重复扫码。

import Foundation
import Security

enum CredentialStore {
    private static let service = "com.asketisch.zhuyemobile.peer-token"

    static func register() {
        zhuye_ios_register_token_store(getToken, setToken, deleteToken)
    }

    private static let getToken: @convention(c) (
        UnsafePointer<CChar>?,
        zhuye_ios_str_cb?,
        UnsafeMutableRawPointer?
    ) -> Int32 = { accountPtr, cb, ctx in
        guard let accountPtr = accountPtr else { return -1 }
        let account = String(cString: accountPtr)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound {
            return 0
        }
        guard status == errSecSuccess,
              let data = result as? Data,
              let value = String(data: data, encoding: .utf8)
        else {
            return status < 0 ? status : -1
        }
        value.withCString { cb?(ctx, $0) }
        return 1
    }

    private static let setToken: @convention(c) (
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?
    ) -> Int32 = { accountPtr, tokenPtr in
        guard let accountPtr = accountPtr, let tokenPtr = tokenPtr else { return -1 }
        let account = String(cString: accountPtr)
        let data = Data(String(cString: tokenPtr).utf8)
        let match: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let attrs: [String: Any] = [
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        var status = SecItemUpdate(match as CFDictionary, attrs as CFDictionary)
        if status == errSecItemNotFound {
            var addQuery = match
            addQuery.merge(attrs) { _, new in new }
            status = SecItemAdd(addQuery as CFDictionary, nil)
        }
        return status == errSecSuccess ? 0 : (status < 0 ? status : -1)
    }

    private static let deleteToken: @convention(c) (
        UnsafePointer<CChar>?
    ) -> Int32 = { accountPtr in
        guard let accountPtr = accountPtr else { return -1 }
        let account = String(cString: accountPtr)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let status = SecItemDelete(query as CFDictionary)
        if status == errSecSuccess || status == errSecItemNotFound {
            return 0
        }
        return status < 0 ? status : -1
    }
}
