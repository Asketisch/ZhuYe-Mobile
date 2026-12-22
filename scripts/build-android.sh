#!/usr/bin/env bash
# 构建 Android APK，并（默认）安装、启动到连接的设备或模拟器上。
#
# 用法：scripts/build-android.sh [--device|--emulator] [--release] [--clean] [--no-run] [--no-build] [--abis a,b] [--screenshot 图片]
#
#   --device      装到连接的真机 / 授权过的 adb 设备（默认）。只编译 arm64-v8a。
#   --emulator    装到正在运行的 Android 模拟器（自动探测 ABI，未连接时跟随宿主机架构）。
#   --release     Release 构建（默认 Debug）。
#   --clean       先清理 Rust 与 Gradle 的产物。
#   --no-run      只构建，不安装、不启动。
#   --no-build    跳过构建，只安装上次的 APK。
#   --abis        指定 ABI 列表，覆盖上面的默认值。
#   --screenshot  启动后等待几秒，用 adb 截屏保存到指定路径。
#
# 真机访问桌面端：手机与桌面登录同一个 Tailscale 账号，在应用里添加设备即可。
# 用局域网调试时，可先 `adb reverse tcp:4732 tcp:4732`，再添加设备 `http://127.0.0.1:4732`。

set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"

usage() {
    sed -n '2,16p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}
parse_common_args device "$@" || { usage; exit 0; }
ANDROID_KIND="$TARGET_KIND"
detect_emulator_abi() {
    local abi=""
    if command -v adb >/dev/null 2>&1; then
        abi="$(adb shell getprop ro.product.cpu.abi 2>/dev/null | tr -d '\r[:space:]' || true)"
    fi
    case "$abi" in
        arm64-v8a|x86_64) echo "$abi"; return 0 ;;
    esac
    if [ "$(uname -m)" = "arm64" ]; then
        echo "arm64-v8a"
    else
        echo "x86_64"
    fi
}

case "$ANDROID_KIND" in
    device)   DEFAULT_ABIS="arm64-v8a" ;;
    emulator) DEFAULT_ABIS="$(detect_emulator_abi)" ;;
    *) die "未知目标：${ANDROID_KIND}（可用 --device 或 --emulator）" ;;
esac
ABIS="${ABIS:-$DEFAULT_ABIS}"

APK_VARIANT="$PROFILE"
GRADLE_TASK="assemble$( [ "$PROFILE" = release ] && echo Release || echo Debug )"
JNI_LIBS="$ANDROID_PROJECT/app/src/main/jniLibs"
APK="$ANDROID_PROJECT/app/build/outputs/apk/$APK_VARIANT/app-$APK_VARIANT.apk"

if [ "${SKIP_BUILD:-false}" = false ]; then
    require_cmd cargo-ndk "cargo install cargo-ndk"
    find_java_home
    find_android_sdk
    GPUI_SRC="$(gpui_mobile_src)"

    step "Android —— $PROFILE —— $ANDROID_KIND —— $ABIS"

    if $DO_CLEAN; then
        info "清理产物…"
        (cd "$REPO_ROOT" && cargo clean $([ "$PROFILE" = release ] && echo --release || true))
        rm -rf "$JNI_LIBS" "$ANDROID_PROJECT/build" "$ANDROID_PROJECT/app/build"
    fi

    step "编译 Rust 动态库（cargo-ndk）"
    # 每次先清空 jniLibs：避免旧 ABI 或改名前的库被打进 APK。
    rm -rf "$JNI_LIBS"
    ndk_args=()
    IFS=',' read -r -a abi_list <<< "$ABIS"
    for abi in "${abi_list[@]}"; do ndk_args+=(-t "$abi"); done
    (cd "$REPO_ROOT" && cargo ndk "${ndk_args[@]}" --platform 26 -o "$JNI_LIBS" build --locked -p "$APP_CRATE" --lib \
        $([ "$PROFILE" = release ] && echo --release || true))
    for abi in "${abi_list[@]}"; do
        # gpui-mobile 声明了 cdylib，cargo-ndk 会额外产出未被引用的 libgpui_mobile.so（debug 下约 394 MB）。
        rm -f "$JNI_LIBS/$abi/libgpui_mobile.so"
        [ -f "$JNI_LIBS/$abi/lib$APP_LIB.so" ] || die "没有生成 $JNI_LIBS/$abi/lib$APP_LIB.so"
        info "lib$APP_LIB.so（${abi}）：$(du -h "$JNI_LIBS/$abi/lib$APP_LIB.so" | cut -f1)"
    done

    step "打包 APK（Gradle ${GRADLE_TASK}）"
    (cd "$ANDROID_PROJECT" && ./gradlew "$GRADLE_TASK" \
        -PGPUI_MOBILE_SRC="$GPUI_SRC" -Pzhuye.abis="$ABIS" --console=plain)
fi
# 未配置发布签名时，Gradle 产出的是 app-release-unsigned.apk，不是 app-release.apk。
if [ ! -f "$APK" ] && [ "$PROFILE" = release ]; then
    unsigned="$ANDROID_PROJECT/app/build/outputs/apk/release/app-release-unsigned.apk"
    if [ -f "$unsigned" ]; then
        APK="$unsigned"
        warn "Release APK 未签名（尚未配置发布签名）。"
    fi
fi
[ -f "$APK" ] || die "找不到 APK：$APK"
info "APK：${APK}（$(du -h "$APK" | cut -f1)）"

if $NO_RUN; then
    info "按 --no-run 跳过安装与启动。"
    exit 0
fi

step "安装并启动"
require_cmd adb "把 Android SDK 的 platform-tools 加进 PATH，或运行 scripts/bootstrap-env.sh"

if ! adb devices 2>/dev/null | grep -E '[[:blank:]](device|emulator)[[:blank:]]*$' >/dev/null; then
    if [ "$ANDROID_KIND" = emulator ]; then
        avd="$(emulator -list-avds 2>/dev/null | head -1 || true)"
        local_img_abi="$( [ "$(uname -m)" = arm64 ] && echo arm64-v8a || echo x86_64 )"
        [ -n "$avd" ] || die "没有可用的模拟器镜像：用 sdkmanager 安装 \"system-images;android-34;google_apis;${local_img_abi}\" 并创建 AVD。"
        info "启动模拟器 ${avd}…"
        emulator -avd "$avd" -no-snapshot-load >/dev/null 2>&1 &
        adb wait-for-device
        until [ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ]; do sleep 2; done
    else
        die "没有连接的 Android 设备：打开 USB 调试并授权后再试，或改用 --emulator。"
    fi
fi

info "安装 APK…"
adb install -r "$APK"
info "启动应用…"
adb shell am start -n "$BUNDLE_ID/dev.gpui.mobile.GpuiActivity" -a android.intent.action.MAIN -c android.intent.category.LAUNCHER

if [ -n "$SHOT_PATH" ]; then
    info "等待界面稳定后截屏…"
    sleep 5
    adb exec-out screencap -p > "$SHOT_PATH"
    info "截图：$SHOT_PATH"
fi
echo
info "日志：adb logcat -s zhuye-mobile"
