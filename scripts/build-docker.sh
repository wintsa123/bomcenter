#!/usr/bin/env bash
# 一键构建 Docker 镜像并（可选）导出离线部署包。
#
# 用法：
#   scripts/build-docker.sh             # 构建镜像 + 生成 dist/ 离线包（tar.gz + compose + 说明）
#   scripts/build-docker.sh --no-save   # 只构建镜像并更新 dist/docker-compose.yml 与说明，不导出 tar.gz
#   scripts/build-docker.sh --no-build  # 不重新构建镜像，直接用本地已有镜像打包
#
# 环境变量：
#   BOMCENTER_IMAGE_NAME  镜像仓库名前缀，默认 bomcenter（即镜像 bomcenter:<VERSION>）
#                         例如 BOMCENTER_IMAGE_NAME=registry.example.com/bomcenter
#
# 等价的手动命令：
#   docker build -f docker/Dockerfile -t bomcenter:0.4.8 .
#   docker save bomcenter:0.4.8 pgvector/pgvector:pg16 | gzip > dist/bomcenter-0.4.8-image.tar.gz
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="$(tr -d '[:space:]' < "$ROOT/VERSION")"
IMAGE_NAME="${BOMCENTER_IMAGE_NAME:-bomcenter}"
IMAGE="${IMAGE_NAME}:${VERSION}"

BUILD=1
SAVE=1

for arg in "$@"; do
  case "$arg" in
    --no-save) SAVE=0 ;;
    --no-build) BUILD=0 ;;
    -h|--help)
      sed -n '2,18p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "未知参数：$arg（可用：--no-save、--no-build）" >&2
      exit 2
      ;;
  esac
done

if ! command -v docker >/dev/null 2>&1; then
  echo "错误：找不到 docker 命令。" >&2
  exit 1
fi

if [ "$BUILD" -eq 1 ]; then
  echo "==> docker build -f docker/Dockerfile -t $IMAGE $ROOT"
  docker build -f "$ROOT/docker/Dockerfile" -t "$IMAGE" "$ROOT"
else
  echo "==> 跳过镜像构建（--no-build），将打包本地已有的 $IMAGE"
fi

if [ "$SAVE" -eq 1 ]; then
  "$ROOT/scripts/package-docker.sh"
else
  "$ROOT/scripts/package-docker.sh" --no-save
fi

echo
echo "完成：镜像 $IMAGE"
echo "离线部署包目录：$ROOT/dist"
