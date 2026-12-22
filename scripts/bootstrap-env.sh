#!/usr/bin/env bash
# 一次装好构建 iOS / Android 应用所需的工具（不需要 sudo，全部装在用户目录或 ~/.cargo）。
#
# 用法：scripts/bootstrap-env.sh [--with-android] [--with-jdk] [--with-xcodegen]
#
# 默认全部安装；也可单独指定只装某一项。脚本可重复执行，已就绪的项目会跳过。
#
# 会做的事：
#   - rustup target add：iOS 三个目标与 Android 两个目标
#   - cargo install cargo-ndk
#   - xcodegen（GitHub Release 解压到 ~/.zhuye-mobile-tools，软链到 ~/.zhuye-mobile-tools/bin）
#   - Temurin JDK 17（Adoptium 官方包，解压到 ~/.zhuye-mobile-tools/jdk17-home）
#   - Android SDK（cmdline-tools 到 ~/Library/Android/sdk，再装 platform-tools / android-34 /
#     build-tools 34.0.0 & 36.0.0 / NDK 27.3.13750724 / 模拟器与 android-34 系统镜像）
#
# Xcode 只能从 App Store 安装（装完后执行：sudo xcode-select -s /Applications/Xcode.app），本脚本只做检测。

set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"

WANT_ANDROID=true; WANT_JDK=true; WANT_XCODEGEN=true; WANT_RUST=true
while [ $# -gt 0 ]; do
    case "$1" in
        --with-android)  WANT_ANDROID=true; WANT_JDK=false; WANT_XCODEGEN=false; WANT_RUST=false ;;
        --with-jdk)      WANT_JDK=true; WANT_ANDROID=false; WANT_XCODEGEN=false; WANT_RUST=false ;;
        --with-xcodegen) WANT_XCODEGEN=true; WANT_ANDROID=false; WANT_JDK=false; WANT_RUST=false ;;
        -h|--help)       sed -n '2,16p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *)               die "未知选项：$1（--help 查看用法）" ;;
    esac
    shift
done

TOOLS_BIN="$USER_TOOLS_DIR/bin"
mkdir -p "$USER_TOOLS_DIR" "$TOOLS_BIN"
export PATH="$TOOLS_BIN:$PATH"

NDK_VERSION="27.3.13750724"
CMDLINE_TOOLS_URL="https://dl.google.com/android/repository/commandlinetools-mac-11076708_latest.zip"
XCODEGEN_ZIP_URL="https://github.com/yonaskolb/XcodeGen/releases/latest/download/xcodegen.zip"

setup_rust_targets() {
    $WANT_RUST || return 0
    step "Rust 目标"
    require_cmd rustup "安装 Rust 工具链（https://rustup.rs）"
    local target
    for target in aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios aarch64-linux-android x86_64-linux-android; do
        if rustup target list --installed 2>/dev/null | grep -qx "$target"; then
            info "已安装 $target"
        else
            info "安装 ${target}…"
            rustup target add "$target"
        fi
    done
}

setup_cargo_ndk() {
    $WANT_RUST || return 0
    step "cargo-ndk"
    if command -v cargo-ndk >/dev/null 2>&1; then
        info "已有 cargo-ndk：$(cargo ndk --version)"
    else
        info "cargo install cargo-ndk --locked…"
        cargo install cargo-ndk --locked
    fi
}

setup_xcodegen() {
    $WANT_XCODEGEN || return 0
    step "XcodeGen"
    if command -v xcodegen >/dev/null 2>&1; then
        info "已有 xcodegen：$(xcodegen --version)"
        return 0
    fi
    local dest="$USER_TOOLS_DIR/xcodegen"
    if [ ! -x "$dest/xcodegen/bin/xcodegen" ]; then
        info "下载 XcodeGen 最新版…"
        mkdir -p "$USER_TOOLS_DIR/xcodegen-download"
        local zip="$USER_TOOLS_DIR/xcodegen-download/xcodegen.zip"
        curl -fL --retry 3 -o "$zip" "$XCODEGEN_ZIP_URL"
        rm -rf "$dest"
        unzip -q -o "$zip" -d "$USER_TOOLS_DIR"
        # 压缩包顶层目录名就是 xcodegen/；老版本可能是 xcodegen-<版本>/，这里统一一下。
        if [ ! -x "$dest/xcodegen/bin/xcodegen" ]; then
            local extracted
            extracted="$(find "$USER_TOOLS_DIR" -maxdepth 1 -type d -name 'xcodegen*' ! -path "$USER_TOOLS_DIR/xcodegen" ! -path "$USER_TOOLS_DIR/xcodegen-download" | head -1)"
            [ -n "$extracted" ] && mv "$extracted" "$dest"
        fi
    fi
    [ -x "$dest/xcodegen/bin/xcodegen" ] || die "XcodeGen 解压后找不到可执行文件（${dest}）"
    ln -sf "$dest/xcodegen/bin/xcodegen" "$TOOLS_BIN/xcodegen"
    info "xcodegen 已安装：$("$TOOLS_BIN/xcodegen" --version)"
}

setup_jdk() {
    $WANT_JDK || return 0
    step "JDK 17（Temurin）"
    local existing
    existing="$(java_home_candidate || true)"
    if [ -n "$existing" ]; then
        export JAVA_HOME="$existing"
        info "已有 JDK：${JAVA_HOME}（$( "$JAVA_HOME/bin/java" -version 2>&1 | head -1 )）"
        return 0
    fi
    local arch="x64"
    [ "$(uname -m)" = arm64 ] && arch="aarch64"
    local url="https://api.adoptium.net/v3/binary/latest/17/ga/mac/${arch}/jdk/hotspot/normal/eclipse"
    info "下载 Temurin 17（${arch}）…"
    mkdir -p "$USER_TOOLS_DIR/jdk17-download"
    curl -fL --retry 3 -o "$USER_TOOLS_DIR/jdk17-download/jdk17.tar.gz" "$url"
    tar -xzf "$USER_TOOLS_DIR/jdk17-download/jdk17.tar.gz" -C "$USER_TOOLS_DIR/jdk17-download"
    local home
    home="$(find "$USER_TOOLS_DIR/jdk17-download" -maxdepth 4 -type d -path '*/Contents/Home' | head -1)"
    [ -n "$home" ] || die "JDK 解压后找不到 Contents/Home 目录"
    ln -sfn "$home" "$USER_TOOLS_DIR/jdk17-home"
    export JAVA_HOME="$home"
    info "JDK 已安装：$JAVA_HOME"
}

setup_android_sdk() {
    $WANT_ANDROID || return 0
    step "Android SDK / NDK"
    find_java_home || die "安装 Android SDK 需要 JDK：先运行 scripts/bootstrap-env.sh --with-jdk"

    local sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
    export ANDROID_HOME="$sdk"
    mkdir -p "$sdk"

    local sdkmanager="$sdk/cmdline-tools/latest/bin/sdkmanager"
    if [ ! -x "$sdkmanager" ]; then
        info "下载 Android 命令行工具…"
        local tmp="$USER_TOOLS_DIR/android-cmdline-tools"
        rm -rf "$tmp" && mkdir -p "$tmp"
        curl -fL --retry 3 -o "$tmp/cmdline-tools.zip" "$CMDLINE_TOOLS_URL"
        unzip -q -o "$tmp/cmdline-tools.zip" -d "$tmp"
        mkdir -p "$sdk/cmdline-tools"
        rm -rf "$sdk/cmdline-tools/latest"
        mv "$tmp/cmdline-tools" "$sdk/cmdline-tools/latest"
        sdkmanager="$sdk/cmdline-tools/latest/bin/sdkmanager"
    fi
    [ -x "$sdkmanager" ] || die "sdkmanager 不可用（${sdkmanager}）"

    local image_abi="x86_64"
    [ "$(uname -m)" = arm64 ] && image_abi="arm64-v8a"
    info "接受许可并安装 SDK 组件（platform-tools、android-34、build-tools 34.0.0/36.0.0、NDK ${NDK_VERSION}、模拟器）…"
    yes | "$sdkmanager" --sdk_root="$sdk" --licenses >/dev/null 2>&1 || true
    "$sdkmanager" --sdk_root="$sdk" \
        "platform-tools" "platforms;android-34" "build-tools;34.0.0" "build-tools;36.0.0" \
        "ndk;$NDK_VERSION" "emulator" "system-images;android-34;google_apis;$image_abi" | tail -1
    info "Android SDK 就绪：$sdk"
}

main() {
    case "$(uname -s)" in
        Darwin) ;;
        *) warn "iOS 只能在 macOS 上构建；其它平台仅能准备 Android 工具。" ;;
    esac

    step "环境检查"
    setup_rust_targets
    setup_cargo_ndk
    setup_xcodegen
    setup_jdk
    setup_android_sdk

    step "工具汇总"
    if xcode-select -p >/dev/null 2>&1 && xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1; then
        info "Xcode：$(xcodebuild -version 2>/dev/null | head -1)"
    else
        warn "未检测到 Xcode：iOS 构建需要从 App Store 安装 Xcode，再执行 sudo xcode-select -s /Applications/Xcode.app"
    fi
    if command -v xcodegen >/dev/null 2>&1 || [ -x "$TOOLS_BIN/xcodegen" ]; then
        info "xcodegen：$("$TOOLS_BIN/xcodegen" --version 2>/dev/null || xcodegen --version)"
    else
        warn "未安装 xcodegen"
    fi
    if [ -d "$HOME/Library/Android/sdk/ndk" ] || [ -n "${ANDROID_HOME:-}" ]; then
        info "Android SDK：${ANDROID_HOME:-$HOME/Library/Android/sdk}"
    else
        warn "未安装 Android SDK"
    fi
    echo
    info "接下来：scripts/build-android.sh --emulator 或 scripts/build-ios.sh --simulator；本机预览用 scripts/run-macos.sh --mock"
}

main
