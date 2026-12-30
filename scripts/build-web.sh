#!/usr/bin/env bash
# 构建前端：web/ -> web/dist
#
# 用法：
#   scripts/build-web.sh
#
# 依赖：Node.js 22+ 与 npm。有 web/package-lock.json 时用 `npm ci`（可复现），
# 否则退回 `npm install`。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WEB_DIR="$ROOT/web"

if ! command -v npm >/dev/null 2>&1; then
  echo "错误：找不到 npm，请先安装 Node.js 22+（含 npm）。" >&2
  exit 1
fi

cd "$WEB_DIR"

if [ -f package-lock.json ]; then
  echo "==> npm ci（web/）"
  npm ci --no-audit --no-fund
else
  echo "==> npm install（web/，未找到 package-lock.json）"
  npm install --no-audit --no-fund
fi

echo "==> npm run build（tsc --noEmit && vite build）"
npm run build

if [ ! -f "$WEB_DIR/dist/index.html" ]; then
  echo "错误：构建结束但未找到 $WEB_DIR/dist/index.html" >&2
  exit 1
fi

echo "前端构建完成：$WEB_DIR/dist"
