#!/usr/bin/env bash
# 一次装好构建 iOS / Android 应用所需的工具（不需要 sudo，全部装在用户目录或 ~/.cargo）。
#
# 用法：scripts/bootstrap-env.sh [--with-android] [--with-jdk] [--with-xcodegen]
#
# 默认全部安装；也可单独指定只装某一项。脚本可重复执行，已就绪的项目会跳过。
#
# 会做的事：
#   - rustup target add：按平台安装 Android 目标（仅 macOS 额外安装 iOS 三个目标）
#   - cargo install cargo-ndk
#   - xcodegen（仅 macOS，固定 2.49.1 并校验官方 SHA-256，解压到 ~/.zhuye-mobile-tools）
#   - Temurin JDK 17（固定 jdk-17.0.21.1+2 并校验 Adoptium 官方 SHA-256）
#   - Android SDK（cmdline-tools 11076708 并校验 Google repository2-3.xml SHA-1；
#     macOS 装到 ~/Library/Android/sdk，Linux 装到 ~/Android/Sdk）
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
        -h|--help)       sed -n '2,17p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *)               die "未知选项：$1（--help 查看用法）" ;;
    esac
    shift
done

TOOLS_BIN="$USER_TOOLS_DIR/bin"
mkdir -p "$USER_TOOLS_DIR" "$TOOLS_BIN"
export PATH="$TOOLS_BIN:$PATH"

HOST_OS="$(uname -s)"
HOST_ARCH="$(uname -m)"
NDK_VERSION="27.3.13750724"
# 官方来源：github.com/yonaskolb/XcodeGen releases/tag/2.49.1（GitHub API digest）
XCODEGEN_VERSION="2.49.1"
XCODEGEN_ZIP_URL="https://github.com/yonaskolb/XcodeGen/releases/download/${XCODEGEN_VERSION}/xcodegen.zip"
XCODEGEN_SHA256="85a9fc411a8d0c1679093b9cd56f6cc4d6b360758eb8a0819cc730e10730f63b"
# 官方来源：api.adoptium.net/v3/assets/latest/17/hotspot（jdk-17.0.21.1+2）
TEMURIN_TAG="jdk-17.0.21.1%2B2"
TEMURIN_VER="17.0.21.1_2"
# 官方来源：dl.google.com/android/repository/repository2-3.xml
case "$HOST_OS" in
    Darwin)
        DEFAULT_ANDROID_SDK="$HOME/Library/Android/sdk"
        CMDLINE_TOOLS_URL="https://dl.google.com/android/repository/commandlinetools-mac-11076708_latest.zip"
        CMDLINE_TOOLS_SHA1="37fb7dd41005b3b4ca6ea48ac27074b6fc4e3236"
        ;;
    Linux)
        DEFAULT_ANDROID_SDK="$HOME/Android/Sdk"
        CMDLINE_TOOLS_URL="https://dl.google.com/android/repository/commandlinetools-linux-11076708_latest.zip"
        CMDLINE_TOOLS_SHA1="d313adb7aedccf6cf0cfca51ec180f0059f5f8f8"
        ;;
    *)
        DEFAULT_ANDROID_SDK="$HOME/Android/Sdk"
        CMDLINE_TOOLS_URL=""
        CMDLINE_TOOLS_SHA1=""
        ;;
esac

verify_digest() {
    local algo="$1" file="$2" expected="$3" actual=""
    if [ "$algo" = "sha256" ]; then
        if command -v sha256sum >/dev/null 2>&1; then
            actual="$(sha256sum "$file" | awk '{print $1}')"
        elif command -v shasum >/dev/null 2>&1; then
            actual="$(shasum -a 256 "$file" | awk '{print $1}')"
        fi
    else
        if command -v sha1sum >/dev/null 2>&1; then
            actual="$(sha1sum "$file" | awk '{print $1}')"
        elif command -v shasum >/dev/null 2>&1; then
            actual="$(shasum -a 1 "$file" | awk '{print $1}')"
        fi
    fi
    if [ -z "$actual" ]; then
        warn "系统缺少 ${algo}sum / shasum，跳过校验：$file"
        return 0
    fi
    [ "$actual" = "$expected" ] || {
        rm -f "$file"
        die "校验和（${algo}）不匹配：expected=${expected} actual=${actual}"
    }
}

setup_rust_targets() {
    $WANT_RUST || return 0
    step "Rust 目标"
    require_cmd rustup "安装 Rust 工具链（https://rustup.rs）"
    local targets=(aarch64-linux-android x86_64-linux-android)
    if [ "$HOST_OS" = "Darwin" ]; then
        targets=(aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios "${targets[@]}")
    fi
    local target
    for target in "${targets[@]}"; do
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
    if [ "$HOST_OS" != "Darwin" ]; then
        warn "XcodeGen 仅用于 macOS/iOS 构建，当前系统（${HOST_OS}）已跳过。"
        return 0
    fi
    if command -v xcodegen >/dev/null 2>&1; then
        info "已有 xcodegen：$(xcodegen --version)"
        return 0
    fi
    local dest="$USER_TOOLS_DIR/xcodegen"
    if [ ! -x "$dest/xcodegen/bin/xcodegen" ]; then
        info "下载 XcodeGen ${XCODEGEN_VERSION}…"
        mkdir -p "$USER_TOOLS_DIR/xcodegen-download"
        local zip="$USER_TOOLS_DIR/xcodegen-download/xcodegen.zip"
        curl -fL --retry 3 -o "$zip" "$XCODEGEN_ZIP_URL"
        verify_digest sha256 "$zip" "$XCODEGEN_SHA256"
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
    local jdk_os="" jdk_arch="" sha256=""
    case "$HOST_OS" in
        Darwin) jdk_os="mac" ;;
        Linux)  jdk_os="linux" ;;
        *)      die "暂不支持在 ${HOST_OS} 上自动安装 Temurin JDK 17，请手动安装并设置 JAVA_HOME。" ;;
    esac
    case "$HOST_ARCH" in
        arm64|aarch64) jdk_arch="aarch64" ;;
        x86_64|amd64)  jdk_arch="x64" ;;
        *)             die "暂不支持在架构 ${HOST_ARCH} 上自动安装 Temurin JDK 17。" ;;
    esac
    case "${jdk_os}-${jdk_arch}" in
        mac-x64)       sha256="63a1469b52a8063a9f70e539f815093f3a33ef71e6f901b5f43545dbe4e72858" ;;
        mac-aarch64)   sha256="2a88ccb044a8fb00957be93245da6357c11b55717511509d147cbcc5d93b2109" ;;
        linux-x64)     sha256="0b0ac5eab6db6abaec68c9913bcddb31321e5da411c45073d520d9c125e6f7b4" ;;
        linux-aarch64) sha256="1d808f4b558e9de63d8ba3ead21ffc8b9de204894eff3c19d52c1480aa17cc58" ;;
    esac
    local url="https://github.com/adoptium/temurin17-binaries/releases/download/${TEMURIN_TAG}/OpenJDK17U-jdk_${jdk_arch}_${jdk_os}_hotspot_${TEMURIN_VER}.tar.gz"
    info "下载 Temurin ${TEMURIN_VER}（${jdk_os}/${jdk_arch}）…"
    mkdir -p "$USER_TOOLS_DIR/jdk17-download"
    local archive="$USER_TOOLS_DIR/jdk17-download/jdk17.tar.gz"
    curl -fL --retry 3 -o "$archive" "$url"
    verify_digest sha256 "$archive" "$sha256"
    tar -xzf "$archive" -C "$USER_TOOLS_DIR/jdk17-download"
    local home=""
    if [ "$jdk_os" = "mac" ]; then
        home="$(find "$USER_TOOLS_DIR/jdk17-download" -maxdepth 4 -type d -path '*/Contents/Home' | head -1)"
        [ -n "$home" ] || die "JDK 解压后找不到 Contents/Home 目录"
    else
        home="$(find "$USER_TOOLS_DIR/jdk17-download" -mindepth 1 -maxdepth 2 -type f -path '*/bin/java' | head -1 | sed 's|/bin/java$||')"
        [ -n "$home" ] || die "JDK 解压后找不到 bin/java 目录"
    fi
    ln -sfn "$home" "$USER_TOOLS_DIR/jdk17-home"
    export JAVA_HOME="$home"
    info "JDK 已安装：$JAVA_HOME"
}

setup_android_sdk() {
    $WANT_ANDROID || return 0
    step "Android SDK / NDK"
    find_java_home

    local sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$DEFAULT_ANDROID_SDK}}"
    export ANDROID_HOME="$sdk"
    mkdir -p "$sdk"

    local sdkmanager="$sdk/cmdline-tools/latest/bin/sdkmanager"
    if [ ! -x "$sdkmanager" ]; then
        [ -n "$CMDLINE_TOOLS_URL" ] || die "暂不支持在 ${HOST_OS} 上自动下载 Android 命令行工具。"
        info "下载 Android 命令行工具（11076708）…"
        local tmp="$USER_TOOLS_DIR/android-cmdline-tools"
        rm -rf "$tmp" && mkdir -p "$tmp"
        curl -fL --retry 3 -o "$tmp/cmdline-tools.zip" "$CMDLINE_TOOLS_URL"
        verify_digest sha1 "$tmp/cmdline-tools.zip" "$CMDLINE_TOOLS_SHA1"
        unzip -q -o "$tmp/cmdline-tools.zip" -d "$tmp"
        mkdir -p "$sdk/cmdline-tools"
        rm -rf "$sdk/cmdline-tools/latest"
        mv "$tmp/cmdline-tools" "$sdk/cmdline-tools/latest"
        sdkmanager="$sdk/cmdline-tools/latest/bin/sdkmanager"
    fi
    [ -x "$sdkmanager" ] || die "sdkmanager 不可用（${sdkmanager}）"

    local image_abi="x86_64"
    case "$HOST_ARCH" in
        arm64|aarch64) image_abi="arm64-v8a" ;;
    esac
    info "接受许可并安装 SDK 组件（platform-tools、android-34、build-tools 34.0.0/36.0.0、NDK ${NDK_VERSION}、模拟器）…"
    yes | "$sdkmanager" --sdk_root="$sdk" --licenses >/dev/null 2>&1 || true
    "$sdkmanager" --sdk_root="$sdk" \
        "platform-tools" "platforms;android-34" "build-tools;34.0.0" "build-tools;36.0.0" \
        "ndk;$NDK_VERSION" "emulator" "system-images;android-34;google_apis;$image_abi" | tail -1
    info "Android SDK 就绪：$sdk"
}

main() {
    case "$HOST_OS" in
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
    if [ "$HOST_OS" = "Darwin" ]; then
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
    fi
    local sdk_dir="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$DEFAULT_ANDROID_SDK}}"
    if [ -d "$sdk_dir/ndk" ]; then
        info "Android SDK：${sdk_dir}"
    else
        warn "未安装 Android SDK"
    fi
    echo
    info "接下来：scripts/build-android.sh --emulator 或 scripts/build-ios.sh --simulator；本机预览用 scripts/run-macos.sh --mock"
}

main
