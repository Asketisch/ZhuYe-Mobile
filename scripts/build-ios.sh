#!/usr/bin/env bash
# 构建 iOS 应用：编译 Rust 静态库 → XcodeGen 生成工程 → xcodebuild 构建并（默认）装到模拟器或真机。
#
# 用法：scripts/build-ios.sh [--simulator|--device] [--release] [--clean] [--no-run] [--screenshot 图片]
#
#   --simulator  装到 iOS 模拟器（默认；无需签名）。Apple Silicon 编 aarch64-apple-ios-sim，
#                Intel 编 x86_64-apple-ios（模拟器只认本机架构）。
#   --device     装到连接的 iPhone。需要开发者团队：设 DEVELOPMENT_TEAM=XXXXXXXXXX，或在 project.yml 里填。
#   --release    Release 构建（默认 Debug）。
#   --clean      先清理 Rust 与 Xcode 的产物。
#   --no-run     只构建，不安装、不启动。
#   --screenshot  启动后等待几秒，用 simctl 截屏保存到指定路径（仅模拟器）。
#
# 需要 Xcode（App Store 安装后执行 `sudo xcode-select -s /Applications/Xcode.app`）与 XcodeGen。

set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"

usage() {
    sed -n '2,14p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}
parse_common_args simulator "$@" || { usage; exit 0; }
IOS_KIND="$TARGET_KIND"
[ "$IOS_KIND" != emulator ] || die "iOS 请用 --simulator 或 --device"

if [ "$IOS_KIND" = simulator ]; then
    RUST_TARGET="$(ios_simulator_triple)"
    SIM_ARCHS="$( [ "$(uname -m)" = arm64 ] && echo arm64 || echo x86_64 )"
    XCODE_SDK="iphonesimulator"
    XCODE_DESTINATION="generic/platform=iOS Simulator"
else
    RUST_TARGET="aarch64-apple-ios"
    SIM_ARCHS="arm64"
    XCODE_SDK="iphoneos"
    XCODE_DESTINATION="generic/platform=iOS"
fi
XCODE_CONFIG="Debug"; [ "$PROFILE" = release ] && XCODE_CONFIG="Release"
PROJECT="$IOS_PROJECT/ZhuYeMobile.xcodeproj"
BUILD_DIR="$IOS_PROJECT/build"
APP_ID="$BUNDLE_ID"

require_cmd xcodegen "brew install xcodegen，或运行 scripts/bootstrap-env.sh 下载到用户目录"
xcode-select -p >/dev/null 2>&1 || die "没有可用的 Xcode：从 App Store 安装后执行 sudo xcode-select -s /Applications/Xcode.app"
xcrun --sdk "$XCODE_SDK" --show-sdk-path >/dev/null 2>&1 || die "找不到 $XCODE_SDK SDK，请确认 Xcode 已完整安装。"

step "iOS —— $PROFILE —— $IOS_KIND —— $RUST_TARGET"
if ! rustup target list --installed 2>/dev/null | grep -qx "$RUST_TARGET"; then
    rustup target add "$RUST_TARGET"
fi

if $DO_CLEAN; then
    info "清理产物…"
    (cd "$REPO_ROOT" && cargo clean --target "$RUST_TARGET")
    rm -rf "$BUILD_DIR"
fi

step "编译 Rust 静态库（${RUST_TARGET}）"
(cd "$REPO_ROOT" && cargo build --locked --lib -p "$APP_CRATE" --target "$RUST_TARGET" $([ "$PROFILE" = release ] && echo --release || true))

step "生成 Xcode 工程（XcodeGen）"
# 模拟器架构随本机变化：通过环境变量交给 project.yml（XcodeGen 生成时展开）。
ZHUYE_RUST_TARGET="$RUST_TARGET" ZHUYE_ARCHS="$SIM_ARCHS" xcodegen generate --spec "$IOS_PROJECT/project.yml"

step "xcodebuild（${XCODE_CONFIG}，${XCODE_SDK}）"
signing=()
[ "$IOS_KIND" = simulator ] && signing=(CODE_SIGNING_ALLOWED=NO) || signing=(-allowProvisioningUpdates CODE_SIGN_STYLE=Automatic)
# 真机签名：在 Xcode 里为 target 选择团队，或设环境变量 DEVELOPMENT_TEAM=XXXXXXXXXX 后重跑。
[ -n "${DEVELOPMENT_TEAM:-}" ] && signing+=(DEVELOPMENT_TEAM="$DEVELOPMENT_TEAM")
mkdir -p "$BUILD_DIR"
XCODE_LOG="$BUILD_DIR/xcodebuild.log"
xcodebuild \
    -project "$PROJECT" -scheme ZhuYeMobile -configuration "$XCODE_CONFIG" \
    -sdk "$XCODE_SDK" -destination "$XCODE_DESTINATION" \
    -derivedDataPath "$BUILD_DIR" "${signing[@]}" \
    build > "$XCODE_LOG" 2>&1 || {
        grep -E "error:|BUILD FAILED" "$XCODE_LOG" | head -20 >&2
        die "xcodebuild 失败，完整日志：$XCODE_LOG"
    }
info "xcodebuild 完成（日志：${XCODE_LOG}）"

APP_PATH="$(find "$BUILD_DIR/Build/Products" -name "ZhuYeMobile.app" -path "*${XCODE_CONFIG}-${XCODE_SDK}*" -type d | head -1)"
[ -n "$APP_PATH" ] || die "找不到构建出的 .app"
info "应用包：$APP_PATH"

if $NO_RUN; then
    info "按 --no-run 跳过安装与启动。"
    exit 0
fi

step "安装并启动"
if [ "$IOS_KIND" = simulator ]; then
    sim_id="$(xcrun simctl list devices booted | grep -E '\(Booted\)' | head -1 | sed -E 's/.*\(([A-F0-9-]+)\).*/\1/' || true)"
    if [ -z "$sim_id" ]; then
        sim_id="$(xcrun simctl list devices available | grep -E 'iPhone' | head -1 | sed -E 's/.*\(([A-F0-9-]+)\).*/\1/' || true)"
        [ -n "$sim_id" ] || die "没有可用的 iPhone 模拟器：在 Xcode 里下载一个运行时。"
        info "启动模拟器 ${sim_id}…"
        xcrun simctl boot "$sim_id" >/dev/null 2>&1 || true
        open -a Simulator
        xcrun simctl bootstatus "$sim_id" -b >/dev/null
    fi
    xcrun simctl install "$sim_id" "$APP_PATH"
    xcrun simctl launch --terminate-running-process "$sim_id" "$APP_ID"
    if [ -n "$SHOT_PATH" ]; then
        info "等待界面稳定后截屏…"
        sleep 5
        xcrun simctl io "$sim_id" screenshot "$SHOT_PATH" >/dev/null
        info "截图：$SHOT_PATH"
    fi
else
    require_cmd xcrun "Xcode 自带 devicectl；请安装 Xcode 15+"
    device_udid="$(xcodebuild -project "$PROJECT" -scheme ZhuYeMobile -showdestinations 2>/dev/null \
        | grep "platform:iOS," | grep -v -e Simulator -e placeholder | head -1 | sed -E 's/.*id:([^,}]+).*/\1/' | tr -d '[:space:]' || true)"
    [ -n "$device_udid" ] || die "没有连接的 iPhone：用 USB 连接、解锁并信任后再试，或改用 --simulator。"
    xcrun devicectl device install app --device "$device_udid" "$APP_PATH" \
        || die "安装到真机失败：确认 DEVELOPMENT_TEAM 是你的开发者团队。"
    xcrun devicectl device process launch --device "$device_udid" "$APP_ID" || true
fi
echo
if [ "$IOS_KIND" = simulator ]; then
    info "日志：xcrun simctl spawn booted log stream --predicate 'process == \"ZhuYeMobile\"'"
else
    info "日志：打开 Xcode → Window → Devices and Simulators → Open Console 过滤 ZhuYeMobile"
fi
