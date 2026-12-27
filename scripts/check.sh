#!/usr/bin/env bash
# 提交前检查：格式、lint（工作区已把 warnings 与 clippy::all 设为 deny）与全部单元测试。
#
# 用法：scripts/check.sh [--no-fmt] [--no-clippy] [--no-test]
#
# 三个步骤可单独跳过，便于本地只跑其中一项；CI 不带参数运行全部。

set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"

RUN_FMT=true; RUN_CLIPPY=true; RUN_TEST=true
while [ $# -gt 0 ]; do
    case "$1" in
        --no-fmt)    RUN_FMT=false ;;
        --no-clippy) RUN_CLIPPY=false ;;
        --no-test)   RUN_TEST=false ;;
        -h|--help)   sed -n '2,6p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *)           die "未知选项：$1（--help 查看用法）" ;;
    esac
    shift
done

cd "$REPO_ROOT"

if $RUN_FMT; then
    step "cargo fmt --check"
    cargo fmt --all -- --check
fi

if $RUN_CLIPPY; then
    step "cargo clippy --locked --workspace --all-targets"
    cargo clippy --locked --workspace --all-targets -- -D warnings
fi

if $RUN_TEST; then
    step "cargo test --locked --workspace"
    cargo test --locked --workspace
fi

echo
info "全部检查通过。"
