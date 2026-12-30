# BOM 配件库（bomcenter）多阶段构建
#
# 在仓库根目录构建：
#   docker build -f docker/Dockerfile -t bomcenter:0.2.0 .
# 或者使用脚本：scripts/build-docker.sh
#
# 可选构建参数（国内网络可直接用默认值，默认已经指向镜像站）：
#   --build-arg NODE_IMAGE=node:22-bookworm-slim
#   --build-arg RUST_IMAGE=rust:bookworm
#   --build-arg DEBIAN_IMAGE=debian:bookworm-slim
#   --build-arg NPM_REGISTRY=https://registry.npmmirror.com
#   --build-arg CARGO_REGISTRY=sparse+https://rsproxy.cn/index/   （留空 = 官方 crates.io）
#
# 产物：/app/bomcenter（二进制）、/app/www（前端静态资源）、/data（数据卷）。

ARG NODE_IMAGE=node:22-bookworm-slim
ARG RUST_IMAGE=rust:bookworm
ARG DEBIAN_IMAGE=debian:bookworm-slim
ARG NPM_REGISTRY=https://registry.npmmirror.com
ARG CARGO_REGISTRY=

# ---------------------------------------------------------------------------
# 阶段 1：构建前端（React + Vite + TypeScript）
# ---------------------------------------------------------------------------
FROM ${NODE_IMAGE} AS web

ARG NPM_REGISTRY
ENV NPM_CONFIG_AUDIT=false \
    NPM_CONFIG_FUND=false \
    NPM_CONFIG_UPDATE_NOTIFIER=false

WORKDIR /src/web

# 先只拷贝依赖清单，让 npm ci 层在源码变化时也能复用缓存。
# web/package-lock.json 的 resolved 指向 registry.npmmirror.com；通过 replace-registry-host=always
# 让 NPM_REGISTRY 参数对 lockfile 也生效（默认同为 registry.npmmirror.com，不会改变行为）。
COPY web/package.json web/package-lock.json ./
RUN npm config set registry "${NPM_REGISTRY}" \
 && npm config set replace-registry-host always \
 && npm ci --no-audit --no-fund

COPY web/ ./
RUN npm run build

# ---------------------------------------------------------------------------
# 阶段 2：构建后端（Rust / axum / SQLite）
# ---------------------------------------------------------------------------
FROM ${RUST_IMAGE} AS server

ARG CARGO_REGISTRY
ENV CARGO_TERM_COLOR=never \
    CARGO_INCREMENTAL=0

WORKDIR /src

# 可选：为 crates.io 配置镜像源（例如 sparse+https://rsproxy.cn/index/）。
# 不设置时使用官方 crates.io。注意镜像必须能提供 Cargo.lock 中锁定的全部 crate 版本。
RUN if [ -n "${CARGO_REGISTRY}" ]; then \
      mkdir -p /usr/local/cargo \
      && printf '[registries.crates-io]\nprotocol = "sparse"\nindex = "%s"\n' "${CARGO_REGISTRY}" >> /usr/local/cargo/config.toml; \
    fi

# 先拷贝清单，再拷贝工作区源码；sqlx::migrate!("./migrations") 在编译期嵌入迁移文件。
COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
# VERSION 不参与编译，但保留在上下文中方便后续扩展（如 --build-arg）。
COPY VERSION ./

# 不依赖 BuildKit 专属语法；在普通 Docker 构建器下也可用。
RUN cargo build --release --locked -p bomcenter

# ---------------------------------------------------------------------------
# 阶段 3：运行镜像
# ---------------------------------------------------------------------------
FROM ${DEBIAN_IMAGE} AS runtime

ENV DEBIAN_FRONTEND=noninteractive

# ca-certificates: TLS 根证书；curl: HEALTHCHECK 使用；libgcc-s1: Rust 二进制运行时依赖
# （debian:bookworm-slim 通常已自带，这里显式声明）；tzdata: 支持 TZ 环境变量。
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates \
      curl \
      libgcc-s1 \
      tzdata \
 && rm -rf /var/lib/apt/lists/*

# 非 root 运行用户（固定 UID/GID 10001，便于卷权限与备份恢复）
RUN groupadd --gid 10001 bomcenter \
 && useradd --uid 10001 --gid 10001 --home-dir /home/bomcenter --create-home \
      --shell /usr/sbin/nologin bomcenter

WORKDIR /app

COPY --from=server /src/target/release/bomcenter /app/bomcenter
COPY --from=web /src/web/dist /app/www

# /data 需要可写：命名卷首次挂载时会继承此目录的属主；绑定挂载请确保宿主机目录对 UID 10001 可写。
RUN mkdir -p /data \
 && chown -R bomcenter:bomcenter /data /app \
 && chmod 0755 /app/bomcenter

# 默认监听所有网卡（容器内），通过 compose 映射到宿主机端口。
# BOM_LOG 仅在未设置 RUST_LOG 时生效（见 crates/bomcenter/src/main.rs）。
ENV BOM_BIND=0.0.0.0:8080 \
    BOM_DATA_DIR=/data \
    BOM_WEB_DIR=/app/www \
    BOM_LOG=info \
    BOM_MAX_UPLOAD_MB=32 \
    BOM_STAGING_TTL_SECS=86400

EXPOSE 8080
VOLUME ["/data"]

USER bomcenter

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD curl -fsS http://127.0.0.1:8080/api/health || exit 1

ENTRYPOINT ["/app/bomcenter"]
