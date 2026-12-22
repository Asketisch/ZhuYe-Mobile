#!/usr/bin/env bash
# 在本机运行 macOS 预览版：与移动端同一份界面代码、手机尺寸窗口，用于快速迭代与端到端验证。
#
# 用法：scripts/run-macos.sh [--release] [--clean] [--mock] [-- 传给预览进程的参数]
#
#   --release    Release 构建（默认 Debug）。
#   --clean      先清理构建产物再编译。
#   --mock       同时启动内置的模拟服务端（mock_sidecar 示例，端口 4733）；未设置 ZHUYE_MOBILE_PEER 时
#                自动指向它。配合 --mock 时工作区默认是 /mock/project。
#
# 启动种子（环境变量，详见 crates/zhuye-mobile-app/src/platform/mod.rs）：
#   ZHUYE_MOBILE_PEER       配对链接或裸地址，启动时写入设备清单
#   ZHUYE_MOBILE_OPEN       peer / chat:<会话 id> / files / file:<路径> / search / git / terminal
#   ZHUYE_MOBILE_SEND       打开会话后自动发送的消息
#   ZHUYE_MOBILE_SEARCH     打开搜索页后自动执行的关键词
#   ZHUYE_MOBILE_WORKSPACE  工作区路径

set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"

usage() {
    sed -n '2,16p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

PROFILE="debug"; DO_CLEAN=false; USE_MOCK=false
while [ $# -gt 0 ]; do
    case "$1" in
        --release) PROFILE="release" ;;
        --clean)   DO_CLEAN=true ;;
        --mock)    USE_MOCK=true ;;
        -h|--help) usage; exit 0 ;;
        --)        shift; break ;;
        *)         die "未知选项：$1（--help 查看用法）" ;;
    esac
    shift
done

MOCK_PORT=4733
MOCK_PID=""
cleanup() {
    if [ -n "$MOCK_PID" ] && kill -0 "$MOCK_PID" 2>/dev/null; then
        kill "$MOCK_PID" 2>/dev/null || true
        wait "$MOCK_PID" 2>/dev/null || true
    fi
}
trap cleanup EXIT

step "编译 macOS 预览版（${PROFILE}）"
if $DO_CLEAN; then
    info "清理产物…"
    (cd "$REPO_ROOT" && cargo clean)
fi
if [ "$PROFILE" = release ]; then
    (cd "$REPO_ROOT" && cargo build -p "$APP_CRATE" --bin zhuye-mobile-preview --release)
else
    (cd "$REPO_ROOT" && cargo build -p "$APP_CRATE" --bin zhuye-mobile-preview)
fi

if $USE_MOCK; then
    step "启动模拟服务端（mock_sidecar，端口 ${MOCK_PORT}）"
    (cd "$REPO_ROOT" && cargo build -p zhuye-mobile-core --example mock_sidecar)
    MOCK_LOG="${TMPDIR:-/tmp}/zhuye-mock-sidecar.log"
    if lsof -nP -iTCP:"$MOCK_PORT" -sTCP:LISTEN >/dev/null 2>&1; then
        info "端口 $MOCK_PORT 已有服务在监听，直接复用（日志：${MOCK_LOG}）。"
    else
        "$REPO_ROOT/target/debug/examples/mock_sidecar" --port "$MOCK_PORT" > "$MOCK_LOG" 2>&1 &
        MOCK_PID=$!
        # 等服务就绪（最多约 5 秒）
        for _ in $(seq 1 25); do
            lsof -nP -iTCP:"$MOCK_PORT" -sTCP:LISTEN >/dev/null 2>&1 && break
            sleep 0.2
        done
        lsof -nP -iTCP:"$MOCK_PORT" -sTCP:LISTEN >/dev/null 2>&1 || die "模拟服务端没有启动成功，见 $MOCK_LOG"
        info "模拟服务端已启动（${MOCK_PID}，日志：${MOCK_LOG}）。"
    fi
    export ZHUYE_MOBILE_PEER="${ZHUYE_MOBILE_PEER:-http://127.0.0.1:$MOCK_PORT}"
    export ZHUYE_MOBILE_WORKSPACE="${ZHUYE_MOBILE_WORKSPACE:-/mock/project}"
fi

BIN="$REPO_ROOT/target/$PROFILE/zhuye-mobile-preview"
[ -x "$BIN" ] || die "找不到预览程序：$BIN"

step "启动预览窗口"
info "ZHUYE_MOBILE_PEER=${ZHUYE_MOBILE_PEER:-（未设置）}  ZHUYE_MOBILE_OPEN=${ZHUYE_MOBILE_OPEN:-（未设置）}"
status=0
"$BIN" "$@" || status=$?
exit "$status"
