# BOM 配件库（bomcenter）

自托管的电子元器件物料库与工程 BOM 管理工具：把散落在 Excel、CSV 和嘉立创 EDA 工程里的 BOM 统一归集到本地物料库，按分类和电气属性筛选复用，并回答"这颗物料用在哪些工程、哪些位号"。

- 后端：Rust（axum + SQLx + SQLite），单二进制，内嵌迁移脚本
- 前端：React + TypeScript + Ant Design + Vite，构建产物由后端直接托管
- 部署：Docker 一条命令启动（`docker compose -f docker/docker-compose.yml up -d --build`，或直接拉取 Docker Hub 镜像 `wintsa/bomcenter:0.2.1`），数据落在单个命名卷里

---

## 功能特性

| 模块 | 能力 |
| --- | --- |
| 物料库 | **卡片式网格**（无左侧栏/表格）：每张卡片显示分类、库存徽章（现有 / 已占用 / 可用）、规格、封装、品牌、MPN、立创料号、属性 chips 与所属**工程 tag**；按关键词、分类、厂商、封装、所属工程、库存状态、已用/未用、电气属性组合筛选与分页排序 |
| 库存与装配扣减 | 每颗物料有「现有库存」，工程 BOM 可一键**装配扣减**（库存不足可强制扣成负数，或整单拒绝）、可**撤销**；库存调整与扣减全部写流水；物料卡片/工程列表实时显示 现有 / 已占用 / 可用 与缺料数 |
| 分类与属性 | 13 个内置分类（可改名、可增删、可调顺序）；8 个内置属性（可改名、改单位、改数据类型、开关可筛选）；自定义属性 |
| 特殊属性筛选 | 对数值型属性（耐压、容差、功率、阻抗……）做 `eq/ne/contains/gte/lte/in/exists` 等筛选（见 [docs/API.md](docs/API.md)） |
| 工程 BOM | 多个工程，每个工程一份 BOM；支持**草稿工程**（不占用库存，可随时转正式）与正式工程；手工新建工程与手工加行（选已有物料或当场新建物料）、改位号/数量/备注/装配状态/确认状态、换料、删除行、合并同物料行；已扣减工程 BOM 自动锁定 |
| 使用关系 | 每颗物料反查被哪些工程使用、用量合计与位号、工程状态（草稿/已扣减）；工程列表统计物料种类、总数量、分类数、缺料行数与图片资产数 |
| 导入 | CSV / Excel 上传 → 选工作表与表头行 → 列映射 → 预览校验 → 提交；嘉立创工程文件（`.epro2` 等）自动解析并**提取原理图页 / PCB 预览图**；三种导入模式（新建工程 / 覆盖已有工程 / 合并到已有工程），可「导入为草稿」 |
| 原理图 / PCB 预览 | 导入的嘉立创工程包内 `IMAGE/` 图片随工程保存；导入向导可看缩略图，工程详情页可看缩略图条并全屏查看 |
| 设置 | 「设置」页：站点名称、**MCP 接入**（开关、令牌轮换、客户端配置 JSON / Prompt / curl 样例、工具清单）、库存规则说明、分类与属性管理 |
| MCP（给 AI 用） | 内置 Streamable-HTTP MCP 服务端（`POST /mcp`），9 个工具：库存总览、搜索物料、物料详情、找替代料、列工程、看工程 BOM、校验新 BOM、保存草稿工程、使用指南；AI 可据此基于现有库存设计新板/列 BOM，避免重复采购。详见 [docs/MCP.md](docs/MCP.md) |
| 导出 | 任意工程导出 UTF-8 BOM 的 CSV（可在 Excel 中直接打开），按当前 BOM 行顺序 |
| 集成 | 全部能力通过 `/api/*` JSON 接口提供，方便脚本或其它系统对接 |

---

## 快速开始

**前提**：Docker Engine 与 Docker Compose v2（`docker compose version` 可用）。

### 方式一：从 Docker Hub 直接拉取（推荐，无需本地构建）

镜像已公开发布到 Docker Hub：[wintsa/bomcenter](https://hub.docker.com/r/wintsa/bomcenter)

- `wintsa/bomcenter:0.2.1`：固定版本（与本文档、离线包一致）
- `wintsa/bomcenter:latest`：最新版本（当前等同 `0.2.1`）

在仓库根目录执行：

```bash
docker compose -f docker/docker-compose.hub.yml up -d
```

Compose 会自动拉取镜像并启动，端口、数据卷与本地构建方式相同（`http://<NAS IP>:18086/`）。
也可以只拉取镜像后手动运行：

```bash
docker pull wintsa/bomcenter:0.2.1
docker run -d --name bomcenter -p 18086:8080 -v bomcenter-data:/data \
  --restart unless-stopped wintsa/bomcenter:0.2.1
```

### 方式二：本地构建

在仓库根目录执行：

```bash
docker compose -f docker/docker-compose.yml up -d --build
```

- 第一次构建会拉取 `node:22-bookworm-slim`、`rust:bookworm`、`gcr.io/distroless/cc-debian12` 并下载 npm 依赖与 Rust crates，需要几分钟；之后改代码重建会复用缓存层。运行镜像是 distroless（约 24MB，无 shell），**只拷贝编译产物**：`/app/bomcenter`（strip + LTO 的 release 二进制）与 `/app/www`（vite 构建产物，无 sourcemap），源码、依赖缓存、构建工具链都留在构建阶段，不会进入镜像。
- 构建完成后浏览器访问：`http://<NAS IP>:18086/`（本机访问 `http://127.0.0.1:18086/`）。
- 容器名为 `bomcenter`，镜像为 `bomcenter:0.2.1`，数据卷为 `bomcenter_bomcenter-data`（挂载到容器内 `/data`）。

常用命令：

```bash
docker compose -f docker/docker-compose.yml ps                 # 查看状态（含 healthy）
docker compose -f docker/docker-compose.yml logs -f bomcenter  # 查看日志
curl -fsS http://127.0.0.1:18086/api/health                    # 健康检查
docker compose -f docker/docker-compose.yml down               # 停止并删除容器（保留数据卷）
```

> 默认构建参数已经为国内网络配置：npm 使用 `https://registry.npmmirror.com`（与 `web/package-lock.json` 中 `resolved` 一致），crates 走官方 `crates.io`。如需更换镜像源，可在 `docker/docker-compose.yml` 的 `build.args` 中设置 `NPM_REGISTRY` / `CARGO_REGISTRY`（见 [Dockerfile 构建参数](#dockerfile-构建参数)）。

### 修改端口

默认把宿主机 `18086` 映射到容器 `8080`（容器内由 `BOM_BIND=0.0.0.0:8080` 决定，不建议改）。改端口只改 Compose 里 `ports` 的**左侧**：

```yaml
ports:
  - "8088:8080"
```

然后重新执行 `docker compose -f docker/docker-compose.yml up -d`。如果宿主机开了防火墙 / 安全组，请放行对应端口。

### 数据卷与持久化

容器内的 `/data` 是唯一的持久化目录（命名卷 `bomcenter-data`，实际卷名为 `bomcenter_bomcenter-data`）：

```
/data
├── bomcenter.db        # SQLite 主库（WAL 模式）
├── bomcenter.db-wal    # WAL 日志（运行时）
├── bomcenter.db-shm    # 共享内存索引（运行时）
└── staging/            # 导入上传的暂存文件（按 token 保存，过期自动清理）
```

- 升级镜像、重建容器不会丢数据（卷独立于容器）。
- 只有执行 `docker compose ... down -v` 或手工 `docker volume rm` 才会删除数据。
- 如果拒绝使用命名卷而改用绑定挂载（`./data:/data`），请先 `chown -R 10001:10001 ./data`——容器以 UID/GID 10001 的非 root 用户运行。

**备份**（推荐先停容器，保证 SQLite 的 db / wal / shm 一致）。

运行镜像是 distroless，**没有 shell 和 `tar`**，所以备份/恢复用一次性容器（`busybox`，也可以用 `alpine`）挂载同一个数据卷来操作：

```bash
# 记下实际卷名（默认 bomcenter_bomcenter-data）
docker compose -f docker/docker-compose.yml config | grep -A2 'bomcenter-data'

docker compose -f docker/docker-compose.yml stop bomcenter
docker run --rm \
  -v bomcenter_bomcenter-data:/data -v "$PWD":/backup \
  busybox tar czf /backup/bomcenter-backup-$(date +%F).tgz -C /data .
docker compose -f docker/docker-compose.yml start bomcenter
```

**恢复**（先停容器，清空卷内容后解压；注意把日期换成实际备份文件名）：

```bash
docker compose -f docker/docker-compose.yml stop bomcenter
docker run --rm \
  -v bomcenter_bomcenter-data:/data -v "$PWD":/backup \
  busybox sh -c 'rm -rf /data/* && tar xzf /backup/bomcenter-backup-YYYY-MM-DD.tgz -C /data --no-same-owner'
docker compose -f docker/docker-compose.yml start bomcenter
```

> 如果确实不想停容器，至少要在同一时刻把 `bomcenter.db`、`bomcenter.db-wal`、`bomcenter.db-shm` 三个文件一起拷走。只拷 `.db` 而漏掉 `-wal` 可能丢失最近的写入；本项目未提供在线 checkpoint 接口，因此仍建议停容器备份。
>
> 不想额外拉 `busybox` 镜像时，也可以直接对卷的宿主机挂载点打包（需要 root 权限）：`MP=$(docker volume inspect -f '{{.Mountpoint}}' bomcenter_bomcenter-data)`，然后 `tar czf bomcenter-backup.tgz -C "$MP" .`；恢复时反向解压到该目录并 `chown -R 10001:10001 "$MP"`。

### 离线部署（目标机无外网 / 不能现场构建）

在能构建（或已有镜像）的机器上执行：

```bash
scripts/build-docker.sh
```

脚本读取仓库根目录的 `VERSION`（当前 `0.2.1`），依次：

1. `docker build -f docker/Dockerfile -t bomcenter:<VERSION> .`
2. 把 `docker/docker-compose.deploy.yml` 复制成 `dist/docker-compose.yml`，并把 `image:` 固定为 `bomcenter:<VERSION>`
3. 生成 `dist/README-Docker.md`（离线部署步骤速查）
4. `docker save bomcenter:<VERSION> | gzip > dist/bomcenter-<VERSION>-image.tar.gz`（并输出 `.sha256`）
5. 打印产物路径与大小

`scripts/build-docker.sh --no-save` 只构建镜像并更新 `dist/` 里的 compose 与说明，不导出 tar.gz；`scripts/package-docker.sh` 则在不重新构建的前提下，对本地已有镜像做导出。

产物目录 `dist/`：

| 文件 | 说明 |
| --- | --- |
| `bomcenter-0.2.1-image.tar.gz` | 离线镜像 |
| `docker-compose.yml` | 纯部署用 Compose（无 `build`，端口 18086、卷、环境变量与开发版一致） |
| `README-Docker.md` | 离线部署速查 |
| `bomcenter-0.2.1-image.tar.gz.sha256` | 校验和 |

把 `dist/` 拷到目标机后：

```bash
docker load -i bomcenter-0.2.1-image.tar.gz
docker compose -f docker-compose.yml up -d
```

升级同理：导入新镜像 tar 后 `docker compose -f docker-compose.yml up -d`（数据卷保留，数据库迁移在启动时自动执行）。

目标机要在线部署纯镜像（不从源码构建）也可以直接使用仓库里的 `docker/docker-compose.deploy.yml`：

```bash
docker load -i bomcenter-0.2.1-image.tar.gz
docker compose -f docker/docker-compose.deploy.yml up -d
```

### 环境变量

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `BOM_BIND` | `127.0.0.1:8787` | TCP 监听地址。Docker 镜像固定设为 `0.0.0.0:8080`，Compose 映射到宿主机 `18086` |
| `BOM_DATA_DIR` | `data`（本地）/ `/data`（Docker） | 数据目录：`bomcenter.db` 与 `staging/` |
| `BOM_WEB_DIR` | `web/dist`（本地）/ `/app/www`（Docker） | 前端构建产物目录 |
| `BOM_LOG` | `info,bomcenter=info,tower_http=info` | `tracing_subscriber` 的 EnvFilter 过滤串（如 `debug`、`info,bomcenter=debug`）。**设置了 `RUST_LOG` 时以 `RUST_LOG` 为准** |
| `BOM_MAX_UPLOAD_MB` | `32` | 单次上传文件大小上限（MB），非正数或非法值回退默认值 |
| `BOM_STAGING_TTL_SECS` | `86400` | 导入暂存文件保留秒数（24 小时），非法值回退默认值 |
| `BOM_BASE_PATH` | 空 | 部署在子路径时的网关前缀（如 `/app/bomcenter`），Docker 默认留空 |
| `BOM_VERSION` | 编译时的 crate 版本（`0.2.1`） | `/api/health` 返回的 `version` 字段 |
| `BOM_SOCKET` | 未设置 | 设置后改为只监听 Unix Socket（供网关转发）；Docker 不使用 |
| `BOM_HEALTHCHECK_ADDR` | 未设置 | 仅 `--healthcheck` 使用：覆盖探测地址（`host:port`）；默认取 `BOM_BIND` 的端口并走 `127.0.0.1` |
| `TZ` | `Asia/Shanghai`（Compose 中设置） | 仅影响日志时间等本地时间显示；distroless 镜像自带 `zoneinfo`（`/usr/share/zoneinfo`） |

Compose 文件里已写入 `BOM_BIND=0.0.0.0:8080`、`BOM_DATA_DIR=/data`、`BOM_WEB_DIR=/app/www`、`BOM_LOG=info`、`TZ=Asia/Shanghai`；需要调整时改 `docker/docker-compose.yml` 的 `environment`。

### 健康检查

- `GET /api/health` 返回 `{"status":"ok","version":"0.2.1","time":"<RFC3339>"}`。
- 镜像内置 `HEALTHCHECK`：每 30 秒执行 `/app/bomcenter --healthcheck`（向 `BOM_BIND` 的端口发 `GET /api/health`，2xx 退出 0），超时 5 秒，启动宽限 10 秒，连续 3 次失败标记 unhealthy。运行镜像里没有 `curl` / `sh`，探活由二进制自己完成。
- `docker compose -f docker/docker-compose.yml ps` 的 STATUS 列会显示 `healthy`；注意健康检查访问的是容器内 8080，改映射端口不影响它。
- 手工探活也可以在宿主机做：`curl -fsS http://127.0.0.1:18086/api/health`。

### 日志

服务日志走标准输出（12-factor 风格），用 `docker logs` / `docker compose logs` 查看，不写文件：

```bash
docker compose -f docker/docker-compose.yml logs -f --tail 200 bomcenter
```

`BOM_LOG` 用 EnvFilter 语法，例如排错时临时开 `debug`：在 `environment` 里把 `BOM_LOG: info` 改为 `BOM_LOG: debug` 后 `docker compose ... up -d`。日志里不包含物料/工程的敏感数据以外的内容；数据库里的内容本身不会被打印（导入文件路径、错误摘要等会出现在 info/warn 级）。

### 升级

- **从源码构建**：`docker compose -f docker/docker-compose.yml up -d --build`（或先 `scripts/build-docker.sh` 再加载镜像）。
- **离线**：目标机 `docker load -i bomcenter-<新版本>-image.tar.gz` 后 `docker compose -f docker-compose.yml up -d`。
- 启动时 `sqlx::migrate!` 会自动执行尚未应用的数据库迁移（当前只有 `0001_init.sql`）；数据卷始终保留。升级前建议按上面的步骤备份一次。
- 跨大版本升级若有数据结构变化，会随仓库的 `crates/bomcenter/migrations/` 一起发布。

### 卸载

```bash
# 只停容器并删除容器与网络，保留数据卷（之后可重新 up -d 恢复）
docker compose -f docker/docker-compose.yml down

# 同时删除数据卷（⚠️ 物料库、工程 BOM、导入暂存全部删除，不可恢复）
docker compose -f docker/docker-compose.yml down -v

# 删除镜像
docker image rm bomcenter:0.2.1
```

### Dockerfile 构建参数

`docker/Dockerfile` 支持以下 `--build-arg`（均可用 Compose 的 `build.args` 传入）：

| 参数 | 默认值 | 说明 |
| --- | --- | --- |
| `NODE_IMAGE` | `node:22-bookworm-slim` | 前端构建镜像 |
| `RUST_IMAGE` | `rust:bookworm` | 后端构建镜像（需支持 Cargo.lock 与 edition 2021） |
| `RUNTIME_IMAGE` | `gcr.io/distroless/cc-debian12` | 运行时基础镜像（约 24MB，含 glibc / libgcc_s / CA 证书 / 时区库，无 shell）。拉不动 `gcr.io` 时改用镜像站：`m.daocloud.io/gcr.io/distroless/cc-debian12` |
| `NPM_REGISTRY` | `https://registry.npmmirror.com` | npm registry；同时开启 `replace-registry-host=always` 让 lockfile 中 `resolved` 的域名也跟随切换 |
| `CARGO_REGISTRY` | 空（官方 crates.io） | 非空时写入 `/usr/local/cargo/config.toml`，例如 `sparse+https://rsproxy.cn/index/` |

### 镜像内容与体积

最终镜像基于 `gcr.io/distroless/cc-debian12`，**只有打包后的文件，没有任何源码**（`web/src`、`crates/`、`Cargo.*`、`*.map` 都在构建阶段）：

```
/app/bomcenter          编译好的 release 二进制（strip + LTO）
/app/www/index.html     前端入口
/app/www/assets/*.js|css  vite 构建产物（无 sourcemap）
/data                    空数据目录（属主 UID/GID 10001，命名卷首次挂载时继承）
```

- 体积：0.2.0（`debian:bookworm-slim` + apt 装 curl/ca-certificates/tzdata，且 `chown -R` 复制出一整层）**109 MB**；0.2.1 改为 distroless、`COPY --chown` 去掉 chown 层、`zip` 只启用 deflate（不再链接 `liblzma.so.5`）后 **33.5 MB**（其中 distroless 基础 23.7 MB、二进制 8.4 MB、前端 1.5 MB）。
- 容器内**没有 shell / curl / 包管理器**：`docker exec -it bomcenter sh` 不可用，排错请看 `docker logs`，健康检查用二进制自带的 `--healthcheck`（见[健康检查](#健康检查)）。
- 容器以 **UID/GID 10001** 运行（distroless 的 `/etc/passwd` 里没有该用户，直接用数字 UID）；已有数据卷里的文件属主就是 10001，所以从 0.2.0 升级不需要改卷权限。
- 若需要自行验证镜像里没有源码：`docker export $(docker create bomcenter:0.2.1) | tar -t | grep -E '\.(rs|ts|tsx|map|toml|lock)$'`（应无输出）。

---

## 使用说明

### 导入 BOM（CSV / Excel）

页面右上角 **「导入 BOM / 嘉立创工程」** 打开三步向导：

1. **上传文件**：支持 `.csv`、`.tsv`、`.txt`、`.xlsx`、`.xls`、`.xlsm`、`.xlsb`、`.ods` 表格，以及嘉立创工程文件（见下节）。表格文本编码自动识别 UTF-8 / GBK（GB18030），分隔符自动探测（逗号、分号、制表符）。
2. **选择工作表与表头、列映射**（仅表格类文件）：多工作表时可切换；表头行自动探测（可在预览里改）；系统按表头别名给出建议映射，你可以手工把 14 个目标字段（位号、数量、型号、封装、MPN、厂商、供应商、供应商料号、装配状态、确认状态、备注、描述、数据手册链接、分类）对应到文件列，并勾选哪些列作为「属性列」。
3. **确认导入**：填写工程名称（默认取文件名），选择导入模式：
   - **新建工程（create）**：新建一个工程，把解析出的 BOM 行写入；
   - **覆盖已有工程（replace）**：清空目标工程原有 BOM 行后写入新解析结果（工程本身保留）；
   - **合并到已有工程（merge）**：与目标工程现有行按物料合并（位号取并集、数量相加），保留其它行。
4. 预览区会展示解析后的行（位号已规范化）、分组统计（行数 / 物料组数 / 位号数 / 总数量）以及警告（缺位号、位号数量与数量列不一致、未知属性等）；提交后返回创建/复用/更新物料数与新增/合并/删除行数。

重复导入同一颗物料时按去重键（立创料号 > MPN+封装 > 值+封装+厂商+分类）复用已有物料，不会产生重复条目。完整字段定义、别名、合并规则与警告码见 [docs/IMPORT_FORMATS.md](docs/IMPORT_FORMATS.md)。

### 导入嘉立创工程（.epro2 等）

直接上传嘉立创 EDA 工程文件：

- 支持 `.epro2`（zip 包；解析其中的 `project2.json` 与 `.epru` 记录流）、`.epro`、`.esch`、`.esch2`、`.zip`（同结构压缩包）以及 `.eprj3` 的 best-effort 解析。
- **不支持 `.eprj2` / `.eprj`（SQLite 格式）**：请先在嘉立创 EDA 中导出为 `.epro2` 再上传。
- 无需列映射：器件（DEVICE）与原理图页上的位号（SCH_PAGE 的 COMPONENT）会自动合并成 BOM 行；器件自带 `Description`/`tags` 中的属性会自动抽取为物料属性；分类按标签和位号自动归类。解析结果同样可以预览，再选择新建/覆盖/合并工程。

### 设置

顶部导航 **「设置」** 页包含 5 个标签：

- **常规**：站点名称（显示在顶栏与浏览器标题）、当前版本、MCP 开关状态；
- **MCP 接入**：MCP 开关、访问令牌（生成/轮换/复制）、端点地址、客户端 `mcpServers` JSON、Prompt 模板、curl / JSON-RPC 示例与工具清单，均可一键复制；
- **库存规则**：现有库存 / 已占用 / 可用量的口径、草稿与扣减规则说明；
- **分类** / **属性**：原「分类与属性」页的功能。

### 库存与装配扣减

- **现有库存**：物料卡片上的「库存」徽章与编辑弹窗里的「现有库存」字段（也可在物料详情抽屉里点「调整库存」写增减量并备注）；每次调整都会生成流水（`GET /api/parts/{id}/stock-movements` 可在抽屉里查看）。
- **已占用**：所有**正式**（`active`）且**未扣减**工程的 BOM 用量合计；草稿工程不占用。
- **可用量** = 现有库存 − 已占用，可为负（超占/缺料）。卡片徽章用颜色区分：有可用量（绿）/ 被占满或为负（橙/红）/ 库存为 0（灰）。
- **装配扣减**：工程详情页点「装配扣减」，按 BOM 用量从现有库存扣除并写流水；库存不足时默认整单拒绝并列出缺口（可勾选「允许扣成负数」强制扣减）；成功后工程变为「已扣减」，BOM 锁定不可改，也不再占用库存。
- **撤销扣减**：工程详情页点「撤销扣减」，按最近一次扣减批次恢复库存并解锁 BOM。
- 删除已扣减的工程**不会**自动返还库存，请先撤销扣减。

### 分类与属性

- 「分类与属性」页管理分类（名称、排序）和属性定义（名称、key、数据类型 text/number、单位、排序、是否可筛选）。
- 13 个内置分类按电子物料习惯预置：电阻、电容、电感/变压器、二极管/LED、晶体管/MOS、集成电路/模块、连接器、开关/按键、晶振/振荡器、传感器、射频/天线、保护器件、机电/其他。
- 8 个内置属性：耐压(v_rating)、容差(%)、温度系数、功率(W)、工作温度、最大额定电压(V)、额定电流(A)、阻抗(Ω)。属性 key 不可随意改；名称和单位可改。
- 导入或新建物料时，未识别的属性名会按「列名/描述字段名」自动注册为自定义属性（key 由英文名 slug 化，纯中文名用哈希生成），并根据样本值推断 text/number 与单位。

### 物料库与 BOM 编辑

- **物料库**：顶部工具条（搜索、分类横向标签、品牌/封装/所属工程/库存状态/使用状态筛选、属性筛选、排序、每页条数）＋ 统计区（物料总数、库存充足、总库存、缺料物料、草稿工程）＋ **卡片网格**。卡片显示分类标签、库存徽章、规格、描述、封装/品牌/MPN/立创料号、属性 chips、所属工程 tag（点击可跳到工程，带草稿/已扣减状态）以及现有/已占用/可用三个数；右上角菜单可调整库存、编辑、删除。点开卡片（或详情按钮）可查看属性、编辑所有字段及属性值、库存流水与「使用于」的工程与位号列表。
- **工程 BOM**：工程列表 → 进入工程详情。可改工程名/描述，新增 BOM 行（选已有物料，或直接填写新物料字段），修改位号、数量、备注、装配状态、确认状态，支持给行换料或直接新建物料，删除行。位号输入支持 `C1,C2`、`C1 C2`、`C1-C3`、`R1~R5` 等写法，保存时自动展开、去重、自然排序（`C1,C2,C10`）。
- **导出 CSV**：工程详情页可将当前 BOM 导出为 UTF-8（带 BOM）CSV，列顺序固定，可在 Excel/WPS 中直接打开。
- **筛选**：物料库顶部可按关键词、分类（横向标签）、厂商、封装、所属工程、库存状态（有可用 / 被占满 / 缺货 / 超占）、已用/未用，以及每个可筛选属性进行筛选（数值属性支持比较与区间）；统计区随全库数据联动更新（`/api/facets`）。

### 原理图与 PCB 预览

- 导入嘉立创 `.epro2` 工程时，包内的 `IMAGE/<docUuid>.webp`（原理图页、PCB 预览图）会被自动提取并随工程保存；导入向导第 2 步显示缩略图，第 3 步显示保存的图片数。
- 工程详情页顶部显示「原理图 / PCB 预览」缩略图条，点击可全屏查看（支持左右切换、放大、下载）；没有图片的工程（CSV/Excel、旧 `.epro`）不显示该区域。
- 图片限制：单张 ≤ 2MB、合计 ≤ 12MB、最多 30 张，超限跳过；支持 `webp`/`png`/`jpg`/`jpeg`。

### 给 AI 用的 MCP 接口

在「设置 → MCP 接入」里打开服务并生成令牌后，外部 AI（Claude Desktop、Cursor、Codex 等）即可通过 `POST http://<站点>/mcp` 使用 9 个工具查询库存、校验新 BOM、找替代料，并把新 BOM 保存为草稿工程（不扣库存、不创建新物料）。客户端配置样例、Prompt 模板、工具参数与返回结构见 [docs/MCP.md](docs/MCP.md)。

### 筛选参数速查

`GET /api/parts` 支持 `q`、`category_id`、`manufacturer`、`package`、`project_id`、`used`、`unused`、`stock`（`in`/`low`/`out`/`over`）、`in_stock`、`attr`、`sort`（含 `available`/`stock`/`reserved`）、`order`、`page`、`page_size`。`attr` 的格式与运算完整说明见 [docs/API.md](docs/API.md#get-apiparts)。

---

## 支持格式与字段映射

导入格式（CSV / Excel / 嘉立创工程）的详细说明、字段别名、位号与数量规则、去重键、属性抽取规则、限制与警告码见 [docs/IMPORT_FORMATS.md](docs/IMPORT_FORMATS.md)。

数据表结构、内置分类/属性、自动归类规则、BOM 合并语义与存储位置见 [docs/DATA_MODEL.md](docs/DATA_MODEL.md)。

HTTP API 每个端点的请求/响应/错误码与示例见 [docs/API.md](docs/API.md)。

---

## 安全说明

- **无内置账号，Docker 版默认不做鉴权**：所有能访问 `18086` 端口的人都能读写全部数据（含删除工程和物料）。请只部署在可信内网，并按需限制来源 IP。
- **MCP 令牌等同站点写权限**（可保存草稿工程），请勿泄露；怀疑泄露时在「设置 → MCP 接入」轮换令牌，不用时关闭 MCP 开关。
- **公网暴露前**必须放在带认证的反向代理（如 Nginx Basic Auth / Authelia / 企业 SSO 网关）之后，并启用 HTTPS；建议保持容器端口只映射到内网地址或本机（如 `127.0.0.1:18086:8080`）再由反代转发。
- 上传大小默认限制 32 MB（`BOM_MAX_UPLOAD_MB`），单次只能上传一个文件；zip 解析有防 zip-bomb 的大小/条目限制（见 [docs/IMPORT_FORMATS.md](docs/IMPORT_FORMATS.md#限制与安全)）。文件类型按扩展名与内容（zip 魔数、文本探测）校验，暂存文件按 `BOM_STAGING_TTL_SECS` 过期清理。
- 服务以非 root 用户（UID/GID 10001，数字 UID）运行在容器内；请勿随意加 `privileged` 或挂载宿主 `/`。
- 接口不返回数据库内部错误细节（统一 `INTERNAL_ERROR` + "服务器内部错误，请查看服务日志"），排错请看容器日志。
- 导入文件解析完全在本机进行，不访问外网。

---

## 目录结构

```
bomcenter/
├── Cargo.toml / Cargo.lock / VERSION   # Rust workspace、依赖锁、版本号（0.2.1）
├── crates/bomcenter/
│   ├── Cargo.toml
│   ├── migrations/0001_init.sql        # 基础表结构（启动时自动迁移）
│   ├── migrations/0002_stock_mcp_assets.sql  # 0.2.0：库存流水、工程状态、设置、工程图片资产
│   ├── src/                            # api_types / config / db / domain / import / mcp / repo / routes / static_files ...
│   └── tests/                          # 集成测试
├── web/                                # React 前端（Vite，构建到 web/dist）
├── docker/
│   ├── Dockerfile                      # 多阶段构建：web -> server -> runtime（distroless，只拷贝编译产物）
│   ├── docker-compose.yml              # 开发/自建镜像（build + 端口 + 卷）
│   ├── docker-compose.deploy.yml       # 纯部署（无 build，供离线 docker load 后使用）
│   └── docker-compose.hub.yml          # 直接拉取 Docker Hub 镜像（wintsa/bomcenter:0.2.1）
├── scripts/
│   ├── build-web.sh                    # npm ci + npm run build
│   ├── build-server.sh                 # cargo build --release --locked -p bomcenter
│   ├── dev.sh                          # 本地开发：构建前端 + cargo run
│   ├── build-docker.sh                 # docker build + 调用 package-docker.sh
│   └── package-docker.sh               # 生成 dist/docker-compose.yml、README-Docker.md、镜像 tar.gz
├── docs/
│   ├── API.md                          # HTTP API 参考
│   ├── DATA_MODEL.md                   # 数据模型与领域规则
│   ├── IMPORT_FORMATS.md               # 导入格式与字段映射
│   └── MCP.md                          # MCP 接口：工具、客户端配置、Prompt 模板
├── dist/                               # 打包产物（离线部署包，git 忽略）
├── .dockerignore
└── README.md
```

---

## 本地开发与测试

**依赖**：Rust 工具链（stable，需能读取 `Cargo.lock`；本机为 1.101，edition 2021）与 Node.js 22+ / npm；可选 Docker 用于验证镜像。

```bash
# 1) 构建前端（npm ci + tsc + vite build -> web/dist）
scripts/build-web.sh

# 2) 构建后端（release 二进制 -> target/release/bomcenter）
scripts/build-server.sh
#   如果 cargo 不在 PATH 中，可指定：BOMCENTER_CARGO_BIN=/vol1/rea-toolchain/rust/cargo/bin scripts/build-server.sh

# 3) 一键本地运行（先构建前端，再 export 环境变量并 cargo run）
scripts/dev.sh
#   默认监听 http://127.0.0.1:8787 ，数据目录 ./data ，前端目录 web/dist
scripts/dev.sh --skip-web     # 跳过前端构建，直接运行后端
```

前端热更新（Vite dev server，`:5173`，把 `/api` 代理到 `127.0.0.1:8787`）：

```bash
# 终端 A：启动后端
scripts/dev.sh --skip-web
# 终端 B：启动 Vite
cd web && npm run dev
```

测试与检查：

```bash
# 后端单元/集成测试
cargo test --locked
# 或指定 cargo 路径
/vol1/rea-toolchain/rust/cargo/bin/cargo test --locked

# 前端类型检查 + 生产构建
cd web && npm run typecheck && npm run build

# 脚本语法检查
bash -n scripts/*.sh

# Compose 配置校验（不启动容器）
docker compose -f docker/docker-compose.yml config
docker compose -f docker/docker-compose.deploy.yml config

# 镜像构建（需要能拉取/已有基础镜像）
scripts/build-docker.sh --no-save
```

本地运行时可用的额外环境变量：`BOM_MAX_UPLOAD_MB`（默认 32）、`BOM_STAGING_TTL_SECS`（默认 86400）、`BOM_BASE_PATH`（留空）、`BOM_LOG`（如 `debug`）；默认值见[环境变量](#环境变量)表。

---

## 文档索引

- [docs/API.md](docs/API.md) — HTTP API：端点、参数、请求/响应结构、错误码与 curl 示例
- [docs/DATA_MODEL.md](docs/DATA_MODEL.md) — SQLite 表结构、内置分类/属性、去重键、BOM 合并语义、读模型
- [docs/IMPORT_FORMATS.md](docs/IMPORT_FORMATS.md) — CSV / Excel / 嘉立创工程格式、字段映射、警告码与限制
- [docs/MCP.md](docs/MCP.md) — MCP 接口：端点、鉴权、协议、9 个工具的参数与返回、客户端配置、Prompt 模板

## 许可证

MIT（见 `Cargo.toml` 中的 `license = "MIT"`）。
