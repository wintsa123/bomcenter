#!/usr/bin/env bash
# 把本地已有的 bomcenter 镜像打包成离线部署包（不执行 docker build）。
#
# 用法：
#   scripts/package-docker.sh             # dist/docker-compose.yml + dist/README-Docker.md + 镜像 tar.gz
#   scripts/package-docker.sh --no-save   # 只更新 compose 与说明，不导出 tar.gz
#
# 前提：本地已存在镜像 bomcenter:<VERSION>（由 scripts/build-docker.sh 或手动 docker build 生成）。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/dist"
VERSION="$(tr -d '[:space:]' < "$ROOT/VERSION")"
IMAGE_NAME="${BOMCENTER_IMAGE_NAME:-bomcenter}"
IMAGE="${IMAGE_NAME}:${VERSION}"

SAVE=1
for arg in "$@"; do
  case "$arg" in
    --no-save) SAVE=0 ;;
    -h|--help)
      sed -n '2,9p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "未知参数：$arg（可用：--no-save）" >&2
      exit 2
      ;;
  esac
done

if ! command -v docker >/dev/null 2>&1; then
  echo "错误：找不到 docker 命令。" >&2
  exit 1
fi

if ! docker image inspect "$IMAGE" >/dev/null 2>&1; then
  echo "错误：本地不存在镜像 $IMAGE。" >&2
  echo "      请先执行 scripts/build-docker.sh，或手动：docker build -f docker/Dockerfile -t $IMAGE ." >&2
  exit 1
fi

mkdir -p "$DIST"

# 1) 部署用 compose：把 image 固定为实际镜像名（替换 deploy 文件里的 ${BOMCENTER_IMAGE:-...} 默认值）
echo "==> 生成 $DIST/docker-compose.yml（image: $IMAGE）"
sed -E "s|^([[:space:]]*image:).*|\1 ${IMAGE}|" "$ROOT/docker/docker-compose.deploy.yml" > "$DIST/docker-compose.yml"

# 2) 离线部署说明
echo "==> 生成 $DIST/README-Docker.md"
cat > "$DIST/README-Docker.md" <<'EOF'
# BOM 配件库 Docker 离线部署

- 镜像：`__IMAGE__`
- 数据卷：`bomcenter_bomcenter-data`（挂载到容器内 `/data`，包含 SQLite 数据库与导入暂存目录）
- 默认访问地址：`http://<宿主机 IP>:18086/`

## 包含文件

| 文件 | 说明 |
| --- | --- |
| `bomcenter-__VERSION__-image.tar.gz` | 离线镜像（`docker save` 后 gzip 压缩） |
| `docker-compose.yml` | 部署用 Compose 配置（不含 build，直接使用已导入的镜像） |
| `README-Docker.md` | 本说明 |

## 部署步骤

1. 导入镜像（只需一次；如已导入新版同名镜像会自动覆盖标签）：

   ```bash
   docker load -i bomcenter-__VERSION__-image.tar.gz
   ```

2. 启动（在 `docker-compose.yml` 所在目录执行；端口 18086、数据卷会自动创建）：

   ```bash
   docker compose -f docker-compose.yml up -d
   ```

3. 查看状态与日志：

   ```bash
   docker compose -f docker-compose.yml ps
   docker compose -f docker-compose.yml logs -f bomcenter
   curl -fsS http://127.0.0.1:18086/api/health
   ```

4. 浏览器访问 `http://<宿主机 IP>:18086/`。

## 修改端口 / 升级 / 卸载

- 改端口：编辑 `docker-compose.yml` 中 `ports` 左侧（例如 `"8088:8080"`），再 `docker compose -f docker-compose.yml up -d`。
- 升级：`docker load -i bomcenter-<新版本>-image.tar.gz` 后 `docker compose -f docker-compose.yml up -d`；数据卷保留，不需要迁移。
- 停止：`docker compose -f docker-compose.yml down`（数据卷保留）。
- 停止并删除数据（谨慎）：`docker compose -f docker-compose.yml down -v`。

## 备份与恢复

数据卷名以 `docker compose -f docker-compose.yml config` 输出的 `volumes` 为准（默认 `bomcenter_bomcenter-data`）。

运行镜像是 distroless（没有 shell 与 `tar`），备份/恢复用一次性的 `busybox` 容器挂载同一个数据卷：

```bash
# 备份（先停容器，保证 SQLite WAL 文件一致）
docker compose -f docker-compose.yml stop bomcenter
docker run --rm \
  -v bomcenter_bomcenter-data:/data -v "$PWD":/backup \
  busybox tar czf /backup/bomcenter-backup-$(date +%F).tgz -C /data .
docker compose -f docker-compose.yml start bomcenter

# 恢复（先停容器，清空卷后解压）
docker compose -f docker-compose.yml stop bomcenter
docker run --rm \
  -v bomcenter_bomcenter-data:/data -v "$PWD":/backup \
  busybox sh -c 'rm -rf /data/* && tar xzf /backup/bomcenter-backup-YYYY-MM-DD.tgz -C /data --no-same-owner'
docker compose -f docker-compose.yml start bomcenter
```

## 注意

- 应用没有内置账号体系，Docker 版默认不鉴权；请只在可信内网使用，公网暴露前请放在带鉴权的反向代理之后。
- 上传限制默认 32 MB（`BOM_MAX_UPLOAD_MB`），导入暂存保留 24 小时（`BOM_STAGING_TTL_SECS`）。
- 镜像只包含打包后的文件（`/app/bomcenter` 二进制、`/app/www` 前端构建产物、空 `/data`），**不含源码**；基于 distroless，容器内没有 shell / curl，健康检查由 `/app/bomcenter --healthcheck` 完成，排错请看 `docker compose logs`。
- 更完整的说明见仓库根目录的 `README.md` 与 `docs/`。
EOF

sed -i "s|__VERSION__|${VERSION}|g; s|__IMAGE__|${IMAGE}|g" "$DIST/README-Docker.md"

# 3) 导出镜像 tar.gz
TAR="$DIST/bomcenter-${VERSION}-image.tar.gz"
if [ "$SAVE" -eq 1 ]; then
  TMP="$TAR.tmp"
  trap 'rm -f "$TMP"' EXIT
  echo "==> 导出镜像：docker save $IMAGE | gzip > $TAR"
  docker save "$IMAGE" | gzip -c > "$TMP"
  mv "$TMP" "$TAR"
  trap - EXIT
fi

echo
echo "==> 产物清单"
ls -lh "$DIST/docker-compose.yml" "$DIST/README-Docker.md"
if [ "$SAVE" -eq 1 ]; then
  ls -lh "$TAR"
  if command -v sha256sum >/dev/null 2>&1; then
    echo "==> SHA-256"
    (cd "$DIST" && sha256sum "$(basename "$TAR")") | tee "$TAR.sha256"
  fi
fi
