#!/usr/bin/env bash
# 各脚本共用的小工具：路径、日志、环境探测。由其它脚本 `source`，不单独执行。
#
# 约定：脚本里一律用 `set -euo pipefail`；需要用户操作的失败用 `die` 报中文提示。

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_CRATE="zhuye-mobile-app"
APP_LIB="zhuye_mobile_app"
BUNDLE_ID="com.asketisch.zhuyemobile"
ANDROID_PROJECT="$REPO_ROOT/platform/android/gradle"
IOS_PROJECT="$REPO_ROOT/platform/ios"
# 不用 sudo 也能装的工具（JDK、xcodegen）放在用户目录下。
USER_TOOLS_DIR="${ZHUYE_TOOLS_DIR:-$HOME/.zhuye-mobile-tools}"

if [ -t 1 ]; then
    C_BOLD=$'\033[1m'; C_GREEN=$'\033[0;32m'; C_YELLOW=$'\033[0;33m'; C_RED=$'\033[0;31m'; C_CYAN=$'\033[0;36m'; C_RESET=$'\033[0m'
else
    C_BOLD=''; C_GREEN=''; C_YELLOW=''; C_RED=''; C_CYAN=''; C_RESET=''
fi
info()  { echo "${C_GREEN}▸${C_RESET} $*"; }
warn()  { echo "${C_YELLOW}⚠${C_RESET} $*" >&2; }
die()   { echo "${C_RED}✘${C_RESET} $*" >&2; exit 1; }
step()  { echo; echo "${C_BOLD}${C_CYAN}== $* ==${C_RESET}"; }

# 解析子命令与开关：--device|--simulator|--emulator、--release、--clean、--no-run、--abis a,b、--screenshot。
# 第一个参数是默认目标；结果写进全局变量 TARGET_KIND / PROFILE / DO_CLEAN / NO_RUN / ABIS / SHOT_PATH。
# 返回 1 表示用户要看帮助（-h/--help），调用方应打印 usage 后退出。
parse_common_args() {
    local default_kind="$1"
    shift
    TARGET_KIND="$default_kind"; PROFILE="debug"; DO_CLEAN=false; NO_RUN=false; ABIS=""; SHOT_PATH=""
    SKIP_BUILD="${SKIP_BUILD:-false}"
    while [ $# -gt 0 ]; do
        case "$1" in
            --device)    TARGET_KIND="device" ;;
            --simulator) TARGET_KIND="simulator" ;;
            --emulator)  TARGET_KIND="emulator" ;;
            --release)   PROFILE="release" ;;
            --clean)     DO_CLEAN=true ;;
            --no-run)    NO_RUN=true ;;
            --no-build)  SKIP_BUILD=true ;;
            --abis)      [ $# -ge 2 ] || die "--abis 需要参数，例如 --abis arm64-v8a,x86_64"; ABIS="$2"; shift ;;
            --screenshot) [ $# -ge 2 ] || die "--screenshot 需要输出路径"; SHOT_PATH="$2"; shift ;;
            -h|--help)   return 1 ;;
            *) die "未知选项：$1" ;;
        esac
        shift
    done
    return 0
}

# gpui-mobile 源码目录（Android 的 Java 胶水直接引用它，不复制进仓库）。
gpui_mobile_src() {
    cargo metadata --format-version 1 --manifest-path "$REPO_ROOT/Cargo.toml" 2>/dev/null \
        | python3 -c '
import json, os, sys
meta = json.load(sys.stdin)
for pkg in meta["packages"]:
    if pkg["name"] == "gpui-mobile":
        print(os.path.dirname(pkg["manifest_path"]))
        break
' || die "无法通过 cargo metadata 定位 gpui-mobile 源码目录"
}

# 探测可用的 JDK 17+ 目录（只输出路径，找不到返回 1，不退出脚本）。
java_home_candidate() {
    local candidate
    for candidate in \
        "${JAVA_HOME:-}" \
        "$(/usr/libexec/java_home -v 17 2>/dev/null || true)" \
        "$(/usr/libexec/java_home 2>/dev/null || true)" \
        "$USER_TOOLS_DIR/jdk17-home" \
        /opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home \
        /usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home; do
        if [ -n "$candidate" ] && [ -x "$candidate/bin/java" ]; then
            echo "$candidate"
            return 0
        fi
    done
    return 1
}

# 找到 JDK 17+ 的目录并导出 JAVA_HOME（Gradle 与 Android 工具要用）。
find_java_home() {
    local candidate
    candidate="$(java_home_candidate || true)"
    [ -n "$candidate" ] || die "找不到 JDK。设置 JAVA_HOME，或先运行 scripts/bootstrap-env.sh --with-jdk 安装到用户目录。"
    export JAVA_HOME="$candidate"
}

# 找到 Android SDK 并导出 ANDROID_HOME / ANDROID_NDK_HOME。
find_android_sdk() {
    if [ -z "${ANDROID_HOME:-}" ] && [ -z "${ANDROID_SDK_ROOT:-}" ]; then
        if [ -d "$HOME/Library/Android/sdk" ]; then
            export ANDROID_HOME="$HOME/Library/Android/sdk"
        elif [ -d "$HOME/Android/Sdk" ]; then
            export ANDROID_HOME="$HOME/Android/Sdk"
        else
            die "找不到 Android SDK：请设置 ANDROID_HOME，或先运行 scripts/bootstrap-env.sh。"
        fi
    fi
    [ -n "${ANDROID_HOME:-}" ] || ANDROID_HOME="$ANDROID_SDK_ROOT"
    export ANDROID_HOME
    if [ -z "${ANDROID_NDK_HOME:-}" ] || [ ! -d "$ANDROID_NDK_HOME" ]; then
        local latest
        latest="$(ls -1 "$ANDROID_HOME/ndk" 2>/dev/null | sort -V | tail -1 || true)"
        [ -n "$latest" ] || die "找不到 Android NDK：用 sdkmanager 安装 \"ndk;27.3.13750724\"，或设置 ANDROID_NDK_HOME。"
        export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/$latest"
    fi
    export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH"
}

require_cmd() {
    command -v "$1" >/dev/null 2>&1 || die "缺少命令 $1：$2"
}

# Intel Mac 的 iOS 模拟器只能跑 x86_64；Apple Silicon 用 aarch64。
ios_simulator_triple() {
    if [ "$(uname -m)" = "arm64" ]; then
        echo "aarch64-apple-ios-sim"
    else
        echo "x86_64-apple-ios"
    fi
}
