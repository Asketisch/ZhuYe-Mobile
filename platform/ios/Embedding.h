// ZhuYe Mobile 导出给宿主的 C 接口（定义在 crates/zhuye-mobile-app/src/platform/ios.rs）。
//
// 本文件同时是 Swift 的桥接头（SWIFT_OBJC_BRIDGING_HEADER），因此把 gpui_ios.h 一并引入，
// Swift 侧才能看到 gpui_ios_* 的声明。
#import <UIKit/UIKit.h>
#include <stdbool.h>
#include "gpui_ios.h"

#ifdef __cplusplus
extern "C" {
#endif

// 嵌入模式入口。钉住的 gpui_ios.h 没有这些声明，上游示例把它们写在 Embedding.h 里。
// 定义在 gpui-mobile 的 src/ios/ffi.rs。
void gpui_ios_set_embedded(void);
void *gpui_ios_view_controller(void *window);
void gpui_ios_layout_view(void *window);

/// 登记启动回调（创建主窗口）；须在主线程、`zhuye_ios_run` 之前调用。
void zhuye_ios_register_app(void);

/// 启动 GPUI 运行循环，立即返回；窗口在原生视图就绪后创建。
void zhuye_ios_run(void);

typedef void (*zhuye_ios_str_cb)(void *ctx, const char *utf8);
typedef int32_t (*zhuye_ios_token_get_fn)(const char *account, zhuye_ios_str_cb cb, void *ctx);
typedef int32_t (*zhuye_ios_token_set_fn)(const char *account, const char *token);
typedef int32_t (*zhuye_ios_token_del_fn)(const char *account);

/// 注册 Swift 侧的相机扫码页面弹出函数。
void zhuye_ios_register_qr_launcher(void (*launcher)(void));

/// 注册 Swift 侧的 Keychain 读写删回调。
void zhuye_ios_register_token_store(
    zhuye_ios_token_get_fn get_fn,
    zhuye_ios_token_set_fn set_fn,
    zhuye_ios_token_del_fn del_fn
);

/// 扫码成功、失败与取消回调。
void zhuye_ios_on_qr_code(const char *utf8);
void zhuye_ios_on_qr_error(const char *utf8);
void zhuye_ios_on_qr_cancelled(void);

#ifdef __cplusplus
}
#endif
