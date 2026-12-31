# BOM 配件库（bomcenter）多阶段构建 —— 运行镜像只含编译产物，不含任何源码
#
# 在仓库根目录构建：
#   docker build -f docker/Dockerfile -t bomcenter:0.4.3 .
# 或者使用脚本：scripts/build-docker.sh
#
# 三个阶段（前两个只用于编译，不会进入最终镜像）：
#   web     —— node:22-bookworm-slim：npm ci + vite build，产出 web/dist
#   server  —— rust:bookworm：cargo build --release，产出 target/release/bomcenter
#   runtime —— gcr.io/distroless/cc-debian12（约 24MB：glibc、libgcc_s、CA 证书、时区库；
#              没有 shell、包管理器、curl）。最终镜像里只有：
#                /app/bomcenter   编译好的可执行文件（strip + LTO）
#                /app/www/        前端构建产物（index.html + assets/*.js|css，无 sourcemap）
#                /data            空数据目录（属主 10001，命名卷首次挂载时继承）
#              源码、node_modules、cargo 缓存、构建工具链全部留在前两个阶段。
#
# 可选构建参数（国内网络可直接用默认值，默认已经指向镜像站）：
#   --build-arg NODE_IMAGE=node:22-bookworm-slim
#   --build-arg RUST_IMAGE=rust:bookworm
#   --build-arg RUNTIME_IMAGE=gcr.io/distroless/cc-debian12
#       国内拉不动 gcr.io 时改用镜像站：
#       --build-arg RUNTIME_IMAGE=m.daocloud.io/gcr.io/distroless/cc-debian12
#   --build-arg NPM_REGISTRY=https://registry.npmmirror.com
#   --build-arg CARGO_REGISTRY=sparse+https://rsproxy.cn/index/   （留空 = 官方 crates.io）
#
# 产物：/app/bomcenter（二进制）、/app/www（前端静态资源）、/data（数据卷）。

ARG NODE_IMAGE=node:22-bookworm-slim
ARG RUST_IMAGE=rust:bookworm
ARG RUNTIME_IMAGE=gcr.io/distroless/cc-debian12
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
# 阶段 2：构建后端（Rust / axum / PostgreSQL）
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

RUN --mount=type=cache,target=/src/target \
    --mount=type=cache,target=/usr/local/cargo/registry \
    cargo build --release --locked -p bomcenter && cp target/release/bomcenter /out-server

# 运行镜像要用的空数据目录：在构建阶段创建并改属主，最终镜像里就不用再 chown
# （在运行镜像里 `chown -R /data /app` 会触发 overlay 复制，白白多出一层，约 10MB）。
RUN mkdir -p /out/data \
 && chown 10001:10001 /out/data

# ---------------------------------------------------------------------------
# 阶段 3：运行镜像（distroless，无 shell；只拷贝编译产物）
# ---------------------------------------------------------------------------
FROM ${RUNTIME_IMAGE} AS runtime

WORKDIR /app

# 用数字 UID/GID 10001（与 0.2.0 及更早版本一致：已有数据卷里的文件属主是 10001，可直接升级）。
# --chown 在 COPY 时直接设定属主，避免额外的 chown 层。
COPY --from=server --chown=10001:10001 /out-server /app/bomcenter
COPY --from=web --chown=10001:10001 /src/web/dist /app/www
COPY --from=server --chown=10001:10001 /out/data /data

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

USER 10001:10001

# 运行镜像没有 curl / sh：健康检查由二进制自己的 --healthcheck 完成
# （向 BOM_BIND 端口发 GET /api/health，2xx 退出 0）。
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["/app/bomcenter", "--healthcheck"]

ENTRYPOINT ["/app/bomcenter"]
