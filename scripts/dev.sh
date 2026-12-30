#!/usr/bin/env bash
# 本地开发启动脚本：
#   1. 构建前端（可用 --skip-web 跳过，适合已在跑 `npm run dev` 或前端未改动时）
#   2. 设置 BOM_WEB_DIR / BOM_DATA_DIR / BOM_BIND / BOM_LOG 环境变量
#   3. cargo run -p bomcenter（前台运行，Ctrl-C 停止）
#
# 用法：
#   scripts/dev.sh                 # 先构建前端，再启动后端，监听 127.0.0.1:8787
#   scripts/dev.sh --skip-web      # 跳过前端构建，直接启动后端
#   BOM_BIND=127.0.0.1:9000 scripts/dev.sh
#
# 前端热更新（可选，另开两个终端）：
#   scripts/dev.sh --skip-web                       # 后端 :8787
#   cd web && npm run dev                           # Vite 开发服务器 :5173，代理 /api 到 :8787
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SKIP_WEB=0

for arg in "$@"; do
  case "$arg" in
    --skip-web) SKIP_WEB=1 ;;
    -h|--help)
      sed -n '2,16p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "未知参数：$arg（可用：--skip-web）" >&2
      exit 2
      ;;
  esac
done

if [ "$SKIP_WEB" -eq 0 ]; then
  "$ROOT/scripts/build-web.sh"
fi

# 与 scripts/build-server.sh 相同的 cargo 查找顺序
CARGO_BIN="${BOMCENTER_CARGO_BIN:-}"
if [ -n "$CARGO_BIN" ] && [ -d "$CARGO_BIN" ]; then
  export PATH="$CARGO_BIN:$PATH"
  CARGO_BIN=""
fi
if [ -z "$CARGO_BIN" ]; then
  if command -v cargo >/dev/null 2>&1; then
    CARGO_BIN="$(command -v cargo)"
  elif [ -x /vol1/rea-toolchain/rust/cargo/bin/cargo ]; then
    export PATH="/vol1/rea-toolchain/rust/cargo/bin:$PATH"
    CARGO_BIN="/vol1/rea-toolchain/rust/cargo/bin/cargo"
  else
    echo "错误：找不到 cargo。请安装 Rust 工具链，或设置 BOMCENTER_CARGO_BIN。" >&2
    exit 1
  fi
fi

export BOM_WEB_DIR="${BOM_WEB_DIR:-$ROOT/web/dist}"
export BOM_DATA_DIR="${BOM_DATA_DIR:-$ROOT/data}"
export BOM_BIND="${BOM_BIND:-127.0.0.1:8787}"
export BOM_LOG="${BOM_LOG:-info,bomcenter=debug}"

mkdir -p "$BOM_DATA_DIR"

cd "$ROOT"
echo "==> bomcenter 本地启动"
echo "    访问地址：http://${BOM_BIND}/"
echo "    前端目录：${BOM_WEB_DIR}"
echo "    数据目录：${BOM_DATA_DIR}"
exec "$CARGO_BIN" run -p bomcenter
