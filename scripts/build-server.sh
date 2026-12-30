#!/usr/bin/env bash
# 构建后端：cargo build --release --locked -p bomcenter
#
# 用法：
#   scripts/build-server.sh
#
# cargo 查找顺序：
#   1. 环境变量 BOMCENTER_CARGO_BIN（可以是 cargo 可执行文件路径，或包含 cargo 的目录）
#   2. 当前 PATH 中的 cargo
#   3. /vol1/rea-toolchain/rust/cargo/bin/cargo（本机可选工具链位置，不存在则忽略）
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

CARGO_BIN="${BOMCENTER_CARGO_BIN:-}"
if [ -n "$CARGO_BIN" ]; then
  if [ -d "$CARGO_BIN" ]; then
    export PATH="$CARGO_BIN:$PATH"
    CARGO_BIN=""
  fi
fi
if [ -z "$CARGO_BIN" ]; then
  if command -v cargo >/dev/null 2>&1; then
    CARGO_BIN="$(command -v cargo)"
  elif [ -x /vol1/rea-toolchain/rust/cargo/bin/cargo ]; then
    export PATH="/vol1/rea-toolchain/rust/cargo/bin:$PATH"
    CARGO_BIN="/vol1/rea-toolchain/rust/cargo/bin/cargo"
  else
    echo "错误：找不到 cargo。请安装 Rust 工具链，或设置 BOMCENTER_CARGO_BIN 指向 cargo 所在目录。" >&2
    exit 1
  fi
fi

echo "==> 使用 cargo：$CARGO_BIN（$("$CARGO_BIN" --version)）"
cd "$ROOT"

echo "==> cargo build --release --locked -p bomcenter"
"$CARGO_BIN" build --release --locked -p bomcenter

BIN="$ROOT/target/release/bomcenter"
if [ ! -x "$BIN" ]; then
  echo "错误：构建结束但未找到可执行文件 $BIN" >&2
  exit 1
fi

echo "后端构建完成：$BIN"
