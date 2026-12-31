<div align="center">
  <img src="web/public/favicon.svg" alt="" width="72" />
  <h1>BOM 配件库</h1>
  <p><strong>管理手头的元器件，核对下一块板子还缺什么。</strong></p>
  <p>
    <a href="VERSION"><img alt="版本 0.3.0" src="https://img.shields.io/badge/bomcenter-0.3.0-2563eb?style=flat-square" /></a>
    <a href="https://hub.docker.com/r/wintsa/bomcenter"><img alt="Docker Hub" src="https://img.shields.io/badge/Docker_Hub-wintsa%2Fbomcenter-0e7490?style=flat-square&amp;logo=docker&amp;logoColor=white" /></a>
    <a href="LICENSE"><img alt="MIT 许可证" src="https://img.shields.io/badge/License-MIT-15803d?style=flat-square" /></a>
  </p>
  <p>
    <a href="#快速开始">快速开始</a> ·
    <a href="#使用说明">使用说明</a> ·
    <a href="#部署与维护">部署与维护</a> ·
    <a href="docs/IMPORT_FORMATS.md">导入格式</a> ·
    <a href="docs/MCP.md">MCP 接入</a> ·
    <a href="docs/API.md">API 文档</a>
  </p>
</div>

BOM 配件库是一个自托管的电子元器件库存与工程管理工具。导入 Excel、CSV 或 EDA 工程后，可以按位号核对用量、定位缺料，也可以从一颗元件反查用过它的所有工程。

![环境监测主板的 BOM 明细，红色行标出短缺物料及缺口数量](docs/images/bom.png)

| [工程概览](docs/images/projects.png) | [PCB 三维预览](docs/images/pcb.png) |
| :---: | :---: |
| [![示例工程列表和缺料统计](docs/images/projects.png)](docs/images/projects.png) | [![环境监测主板的 Three.js 封装示意图](docs/images/pcb.png)](docs/images/pcb.png) |

## 快速开始

在安装了 Git 和 Docker Compose v2 的主机上运行以下命令，直接构建当前版本。已有仓库副本时，从项目根目录执行最后一行即可。

```bash
git clone https://github.com/wintsa123/bomcenter.git
cd bomcenter
docker compose -f docker/docker-compose.yml up -d --build
```

打开 **[http://localhost:18086](http://localhost:18086)**。部署在 NAS 上时，将 `localhost` 换成 NAS 的局域网地址。

> [!IMPORTANT]
> 网页默认没有账号验证。能访问端口的人可以修改或删除数据。请限制访问范围，公网访问需配置带认证的反向代理和 HTTPS。详见[安全说明](#安全说明)。

## 使用说明

**先选导入入口。** 工程记录设计需要的物料，物料库记录手头的实物。导入设计文件不会自动增加库存。

| 手头有什么 | 从哪里开始 | 确认后会发生什么 |
| --- | --- | --- |
| 实物盘点表 | 物料库 → 导入 BOM / 工程 → BOM 清单 | 合并相同物料，登记首次入库数量，保留已有库存 |
| 嘉立创、KiCad、Eagle、Altium 工程或设计 BOM | 工程 → 导入工程 | 生成工程明细，按库存标出缺料行 |
| 已有工程和一批到货的元件 | 工程 → BOM 入库，或物料库 → 导入 BOM / 工程 → 已有工程 | 勾选实际到货的物料，逐项填数量或按套数填充 |
| 已装配的板子 | 工程详情 → 装配扣减库存 | 扣减实物库存、写入流水并锁定 BOM，可撤销 |

**举个例子。** 手头有 100 颗 10 kΩ 电阻，两个待装配工程分别需要 60 颗和 50 颗。物料库仍显示 100 颗，两个工程都能看到 10 颗的缺口。装配第一个工程后，现有库存变为 40 颗，第二个工程仍缺 10 颗。

<details>
<summary><strong>导入表格和 EDA 工程</strong></summary>

### 导入 BOM（CSV / Excel）

物料库右上角「导入 BOM / 工程」可以选择 BOM 清单或已有工程。清单按数量合并入库，不生成工程。已有工程可勾选物料、修改实物数量或按套数填充。已入库物料的数量保持不变。

工程页右上角「导入工程」打开三步向导。

1. **上传文件**：支持 `.csv`、`.tsv`、`.txt`、`.xlsx`、`.xls`、`.xlsm`、`.xlsb`、`.ods` 表格，以及嘉立创工程文件、KiCad / Eagle / Altium 工程文件（见下节）。表格文本编码自动识别 UTF-8 / GBK（GB18030），分隔符自动探测（逗号、分号、制表符）。
2. **选择工作表与表头、列映射**（仅表格类文件）：多工作表时可切换；表头行自动探测（可在预览里改）；系统按表头别名给出建议映射，你可以手工把 14 个目标字段（位号、数量、型号、封装、MPN、厂商、供应商、供应商料号、装配状态、确认状态、备注、描述、数据手册链接、分类）对应到文件列，并勾选哪些列作为「属性列」。
3. **确认导入**：填写工程名称（默认取文件名），选择导入模式：
   - **导入为新工程（create）**：新建一个工程，把解析出的 BOM 行写入；
   - **覆盖已有工程（replace）**：清空目标工程原有 BOM 行后写入新解析结果（工程本身保留）；
   - **合并到已有工程（merge）**：与目标工程现有行按物料合并（位号取并集、数量相加），保留其它行。
4. 预览区会展示解析后的行（位号已规范化）、分组统计（行数 / 物料组数 / 位号数 / 总数量）以及警告（缺位号、位号数量与数量列不一致、未知属性等）；提交后返回创建/复用/更新物料数与新增/合并/删除行数。

重复导入同一颗物料时按去重键（立创料号 > MPN+封装 > 值+封装+厂商+分类）复用已有物料，不会产生重复条目。完整字段定义、别名、合并规则与警告码见 [docs/IMPORT_FORMATS.md](docs/IMPORT_FORMATS.md)。

### 导入嘉立创工程（.epro2 等）

直接上传嘉立创 EDA 工程文件：

- 支持 `.epro2`（zip 包；解析其中的 `project2.json` 与 `.epru` 记录流）、`.epro`、`.esch`、`.esch2`、`.zip`（同结构压缩包）以及 `.eprj3` 的 best-effort 解析。
- **不支持 `.eprj2` / `.eprj`（SQLite 格式）**：请先在嘉立创 EDA 中导出为 `.epro2` 再上传。
- 无需列映射：器件（DEVICE）与原理图页上的位号（SCH_PAGE 的 COMPONENT）会自动合并成 BOM 行；器件自带 `Description`/`tags` 中的属性会自动抽取为物料属性；分类按标签和位号自动归类。解析结果同样可以预览，再选择新建/覆盖/合并工程。

### 导入 KiCad / Eagle / Altium 等 EDA 工程（0.3.0）

- **KiCad**：直接上传 `.kicad_pcb`、`.kicad_sch`，或打包的 `.zip`（含原理图 + PCB）。原理图给 BOM（Reference/Value/Footprint/MPN/LCSC Part 等属性），PCB 给板框（Edge.Cuts）与元件位置/封装尺寸用于 3D 预览；`.kicad_pcb` 单独上传时用 PCB 封装生成 BOM。
- **Eagle**：上传 `.sch`（BOM）或 `.brd`（BOM + 3D）或 `.zip`；封装名、焊盘尺寸与 layer 20 板框自动识别。
- **Altium**：上传 `.SchDoc`（BOM）或 `.PcbDoc`（BOM，无 3D 坐标）或工程 `.zip`；`.PcbDoc` 的 3D 需要配置 `kicad-cli` 转换器。
- **其他大厂格式**：OrCAD/Allegro（`.dsn`）、PADS（`.sch`/`.pcb`/`.asc`）、DipTrace、CADSTAR、LTspice、EasyEDA 等，服务器设置环境变量 `BOM_KICAD_CLI` 指向 KiCad 11+ 的 `kicad-cli` 即可自动转换导入；未配置时请先在原软件导出 BOM（CSV/Excel）导入。
- 导入预览会显示「可查看 3D」标记（有 PCB 数据时）；提交后工程详情页点「3D 预览」可拖动查看 PCB 三维示意（板框 + 元件块，按封装估算高度）。
- 导入工程新建的物料**默认不加入物料库**（`in_library=false`），工程详情页顶部「BOM 导入物料库 (N)」按钮打开明细表，可逐项填写入库数量，或输入「套数」一键按 `BOM 用量 × 套数` 填充；确认后物料变为已入库并写入现有库存与流水。
- 不支持的旧版 KiCad 5 `.sch`（返回 `UNSUPPORTED_KICAD_LEGACY`）请在 KiCad 6+ 另存为新格式。

</details>

<details>
<summary><strong>物料筛选、库存、装配与 PCB 预览</strong></summary>

### 设置

顶部导航 **「设置」** 页包含 5 个标签：

- **常规**：站点名称（显示在顶栏与浏览器标题）、当前版本、MCP 开关状态；
- **MCP 接入**：MCP 开关、访问令牌（生成/轮换/复制）、端点地址、客户端 `mcpServers` JSON、Prompt 模板、curl / JSON-RPC 示例与工具清单，均可一键复制；
- **库存规则**：现有库存 / 已占用 / 可用量的口径、占用与扣减规则说明；
- **分类** / **属性**：原「分类与属性」页的功能。

### 库存与装配扣减

- **现有库存**：物料卡片上的「库存」徽章与编辑弹窗里的「现有库存」字段（也可在物料详情抽屉里点「调整库存」写增减量并备注）；每次调整都会生成流水（`GET /api/parts/{id}/stock-movements` 可在抽屉里查看）。
- **已占用**为所有未扣减工程的 BOM 用量合计。升级后原有工程统一计入，现有库存不变。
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

- **物料库**显示所有已入库物料。按分类、厂家、封装、所属工程和电气属性查找元件。打开卡片即可查看位号、用量和库存流水，也可以上传图片或调整库存。
- **工程**：工程列表 → 进入工程详情。可改工程名/描述，新增 BOM 行（选已有物料，或直接填写新物料字段），修改位号、备注、装配状态、确认状态，支持给行换料或直接新建物料，删除行。位号输入支持 `C1,C2`、`C1 C2`、`C1-C3`、`R1~R5` 等写法，保存时自动展开、去重、自然排序（`C1,C2,C10`）。**数量不再手填，由位号数自动决定**。BOM 明细是单一 AG Grid 表格（不按分类拆分），列头可筛选/排序，缺料行整行红色，顶部支持关键词/分类/确认状态/仅看缺料/属性筛选。
- **导出 CSV**：工程详情页可将当前 BOM 导出为 UTF-8（带 BOM）CSV，列顺序固定，可在 Excel/WPS 中直接打开。
- **筛选**：物料库顶部可按关键词、分类（横向标签）、厂商、封装、所属工程、库存状态（有可用 / 被占满 / 缺货 / 超占）、已用/未用，以及每个可筛选属性进行筛选（数值属性支持比较与区间）；统计区随全库数据联动更新（`/api/facets`）。

### 原理图与 PCB 预览

- 导入嘉立创 `.epro2` 工程时，包内的 `IMAGE/<docUuid>.webp`（原理图页、PCB 预览图）会被自动提取并随工程保存；导入向导第 2 步显示缩略图，第 3 步显示保存的图片数。
- 工程详情页顶部显示「原理图 / PCB 预览」缩略图条，点击可全屏查看（支持左右切换、放大、下载）；没有图片的工程（CSV/Excel、旧 `.epro`）不显示该区域。
- 图片限制：单张 ≤ 2MB、合计 ≤ 12MB、最多 30 张，超限跳过；支持 `webp`/`png`/`jpg`/`jpeg`。
- **PCB 3D 预览（0.3.0）**：工程详情页顶部「3D 预览」按钮（工程有 PCB 数据时可用）打开 Three.js 三维视图：板框按实际外形挤出板厚（1.6mm），每个元件渲染为对应封装尺寸的方块并带旋转/顶层底层，支持正面、背面、复位，可**拖动旋转 · 滚轮缩放 · 右键平移**。数据来自导入时从 KiCad `.kicad_pcb`、Eagle `.brd`、嘉立创 `.epro2` 本地解析计算的结果，不依赖任何上传的 3D 模型或效果图。

</details>

<details>
<summary><strong>MCP 接入与筛选参数</strong></summary>

### 给 AI 用的 MCP 接口

在「设置 → MCP 接入」里打开服务并生成令牌后，外部 AI（Claude Desktop、Cursor、Codex 等）即可通过 `POST http://<站点>/mcp` 使用 9 个工具查询库存、校验新 BOM、找替代料，并把新 BOM 保存为工程（不扣库存、不创建新物料）。客户端配置样例、Prompt 模板、工具参数与返回结构见 [docs/MCP.md](docs/MCP.md)。

### 筛选参数速查

`GET /api/parts` 支持 `q`、`category_id`、`manufacturer`、`package`、`project_id`、`used`、`unused`、`stock`（`in`/`low`/`out`/`over`/`all`）、`include_unavailable`、`in_stock`、`attr`、`sort`（含 `available`/`stock`/`reserved`）、`order`、`page`、`page_size`。0.3.0：默认只列已入库（`in_library=true`）且可用量 > 0 的物料；传 `stock=all` 或 `include_unavailable=true` 可包含可用量 ≤ 0 的物料。`attr` 的格式与运算完整说明见 [docs/API.md](docs/API.md#get-apiparts)。

</details>

## 部署与维护

使用预构建镜像前，请在 [Docker Hub 标签列表](https://hub.docker.com/r/wintsa/bomcenter/tags) 确认目标版本可用。源码构建和镜像部署共用容器名、端口和数据卷，选择一种方式即可。

```bash
# 从仓库根目录拉取固定版本
docker compose -f docker/docker-compose.hub.yml up -d

# 或者不克隆仓库，直接运行已发布的镜像
docker run -d --name bomcenter -p 18086:8080 \
  -v bomcenter_bomcenter-data:/data \
  --restart unless-stopped wintsa/bomcenter:0.3.0
```

| 服务地址 | 数据卷 | 容器用户 | 健康检查 |
| --- | --- | --- | --- |
| `http://<主机 IP>:18086` | `bomcenter_bomcenter-data` → `/data` | `10001:10001` | [检查本机服务](http://localhost:18086/api/health) |

> [!NOTE]
> 升级前请备份数据卷。0.3.0 会保留旧草稿并将其计入未装配用量，实物库存保持不变。MCP 客户端请将保存工具更新为 `save_bom`。

<details>
<summary><strong>本地构建、常用命令与端口配置</strong></summary>

- 第一次构建会拉取 `node:22-bookworm-slim`、`rust:bookworm`、`gcr.io/distroless/cc-debian12` 并下载 npm 依赖与 Rust crates，需要几分钟；之后改代码重建会复用缓存层。运行镜像是 distroless（约 24MB，无 shell），**只拷贝编译产物**：`/app/bomcenter`（strip + LTO 的 release 二进制）与 `/app/www`（vite 构建产物，无 sourcemap），源码、依赖缓存、构建工具链都留在构建阶段，不会进入镜像。
- 构建完成后浏览器访问：`http://<NAS IP>:18086/`（本机访问 `http://127.0.0.1:18086/`）。
- 容器名为 `bomcenter`，镜像为 `bomcenter:0.3.0`，数据卷为 `bomcenter_bomcenter-data`（挂载到容器内 `/data`）。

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

</details>

<details>
<summary><strong>数据卷、备份与恢复</strong></summary>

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

**恢复前务必另存当前数据卷。** 下列操作会清空卷中现有内容，请先替换备份文件名并确认备份可用。

```bash
docker compose -f docker/docker-compose.yml stop bomcenter
docker run --rm \
  -v bomcenter_bomcenter-data:/data -v "$PWD":/backup \
  busybox sh -c 'tar tzf /backup/bomcenter-backup-YYYY-MM-DD.tgz >/dev/null && rm -rf /data/* && tar xzf /backup/bomcenter-backup-YYYY-MM-DD.tgz -C /data && chown -R 10001:10001 /data'
docker compose -f docker/docker-compose.yml start bomcenter
```

> 如果确实不想停容器，至少要在同一时刻把 `bomcenter.db`、`bomcenter.db-wal`、`bomcenter.db-shm` 三个文件一起拷走。只拷 `.db` 而漏掉 `-wal` 可能丢失最近的写入；本项目未提供在线 checkpoint 接口，因此仍建议停容器备份。
>
> 不想额外拉 `busybox` 镜像时，也可以直接对卷的宿主机挂载点打包（需要 root 权限）：`MP=$(docker volume inspect -f '{{.Mountpoint}}' bomcenter_bomcenter-data)`，然后 `tar czf bomcenter-backup.tgz -C "$MP" .`；恢复时反向解压到该目录并 `chown -R 10001:10001 "$MP"`。

</details>

<details>
<summary><strong>离线部署</strong></summary>

### 离线部署（目标机无外网 / 不能现场构建）

在能构建（或已有镜像）的机器上执行：

```bash
scripts/build-docker.sh
```

脚本读取仓库根目录的 `VERSION`（当前 `0.3.0`），依次：

1. `docker build -f docker/Dockerfile -t bomcenter:<VERSION> .`
2. 把 `docker/docker-compose.deploy.yml` 复制成 `dist/docker-compose.yml`，并把 `image:` 固定为 `bomcenter:<VERSION>`
3. 生成 `dist/README-Docker.md`（离线部署步骤速查）
4. `docker save bomcenter:<VERSION> | gzip > dist/bomcenter-<VERSION>-image.tar.gz`（并输出 `.sha256`）
5. 打印产物路径与大小

`scripts/build-docker.sh --no-save` 只构建镜像并更新 `dist/` 里的 compose 与说明，不导出 tar.gz；`scripts/package-docker.sh` 则在不重新构建的前提下，对本地已有镜像做导出。

产物目录 `dist/`：

| 文件 | 说明 |
| --- | --- |
| `bomcenter-0.3.0-image.tar.gz` | 离线镜像 |
| `docker-compose.yml` | 纯部署用 Compose（无 `build`，端口 18086、卷、环境变量与开发版一致） |
| `README-Docker.md` | 离线部署速查 |
| `bomcenter-0.3.0-image.tar.gz.sha256` | 校验和 |

把 `dist/` 拷到目标机后：

```bash
docker load -i bomcenter-0.3.0-image.tar.gz
docker compose -f docker-compose.yml up -d
```

升级同理：导入新镜像 tar 后 `docker compose -f docker-compose.yml up -d`（数据卷保留，数据库迁移在启动时自动执行）。

目标机要在线部署纯镜像（不从源码构建）也可以直接使用仓库里的 `docker/docker-compose.deploy.yml`：

```bash
docker load -i bomcenter-0.3.0-image.tar.gz
docker compose -f docker/docker-compose.deploy.yml up -d
```

</details>

<details>
<summary><strong>环境变量、健康检查、日志与升级</strong></summary>

### 环境变量

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `BOM_BIND` | `127.0.0.1:8787` | TCP 监听地址。Docker 镜像固定设为 `0.0.0.0:8080`，Compose 映射到宿主机 `18086` |
| `BOM_DATA_DIR` | `data`（本地）/ `/data`（Docker） | 数据目录：`bomcenter.db` 与 `staging/` |
| `BOM_WEB_DIR` | `web/dist`（本地）/ `/app/www`（Docker） | 前端构建产物目录 |
| `BOM_LOG` | `info,bomcenter=info,tower_http=info` | `tracing_subscriber` 的 EnvFilter 过滤串（如 `debug`、`info,bomcenter=debug`）。**设置了 `RUST_LOG` 时以 `RUST_LOG` 为准** |
| `BOM_MAX_UPLOAD_MB` | `32` | 单次上传文件大小上限（MB），非正数或非法值回退默认值 |
| `BOM_STAGING_TTL_SECS` | `86400` | 导入暂存文件保留秒数（24 小时），非法值回退默认值 |
| `BOM_IMAGE_FETCH` | `1`（默认，开启）/`0`（关闭外网抓取） | 0.3.0：是否允许从 LCSC/JLCPCB 抓取物料图片（离线/内网环境可关闭） |
| `BOM_KICAD_CLI` | 可选的 `kicad-cli` 路径；`off`/`false` 禁用 | 0.3.0：外部 KiCad 11+ 命令行转换器（OrCAD/PADS/DipTrace/CADSTAR/LTspice 等格式）；未设置时依次查找 `/opt/kicad/bin`、`/usr/bin`、`/usr/local/bin` 与 PATH |
| `BOM_BASE_PATH` | 空 | 部署在子路径时的网关前缀（如 `/app/bomcenter`），Docker 默认留空 |
| `BOM_VERSION` | 编译时的 crate 版本（`0.3.0`） | `/api/health` 返回的 `version` 字段 |
| `BOM_SOCKET` | 未设置 | 设置后改为只监听 Unix Socket（供网关转发）；Docker 不使用 |
| `BOM_HEALTHCHECK_ADDR` | 未设置 | 仅 `--healthcheck` 使用：覆盖探测地址（`host:port`）；默认取 `BOM_BIND` 的端口并走 `127.0.0.1` |
| `TZ` | `Asia/Shanghai`（Compose 中设置） | 仅影响日志时间等本地时间显示；distroless 镜像自带 `zoneinfo`（`/usr/share/zoneinfo`） |

Compose 文件里已写入 `BOM_BIND=0.0.0.0:8080`、`BOM_DATA_DIR=/data`、`BOM_WEB_DIR=/app/www`、`BOM_LOG=info`、`TZ=Asia/Shanghai`；需要调整时改 `docker/docker-compose.yml` 的 `environment`。

### 健康检查

- `GET /api/health` 返回 `{"status":"ok","version":"0.3.0","time":"<RFC3339>"}`。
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
- 启动时 `sqlx::migrate!` 会自动执行尚未应用的数据库迁移；数据卷始终保留。升级前建议按上面的步骤备份一次。
- 跨大版本升级若有数据结构变化，会随仓库的 `crates/bomcenter/migrations/` 一起发布。

</details>

<details>
<summary><strong>Dockerfile 构建参数与镜像内容</strong></summary>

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

- 本次构建的 0.3.0 镜像约 38.7 MB，离线压缩包约 15 MB（Linux amd64）。
- 容器内**没有 shell / curl / 包管理器**：`docker exec -it bomcenter sh` 不可用，排错请看 `docker logs`，健康检查用二进制自带的 `--healthcheck`（见[健康检查](#健康检查)）。
- 容器以 **UID/GID 10001** 运行（distroless 的 `/etc/passwd` 里没有该用户，直接用数字 UID）；已有数据卷里的文件属主就是 10001，所以从 0.2.0 升级不需要改卷权限。
- 若需要自行验证镜像里没有源码：`docker export $(docker create bomcenter:0.3.0) | tar -t | grep -E '\.(rs|ts|tsx|map|toml|lock)$'`（应无输出）。

</details>

<details>
<summary><strong>卸载与清理数据</strong></summary>

### 卸载

```bash
# 只停容器并删除容器与网络，保留数据卷（之后可重新 up -d 恢复）
docker compose -f docker/docker-compose.yml down

# 同时删除数据卷（⚠️ 物料库、工程 BOM、导入暂存全部删除，不可恢复）
docker compose -f docker/docker-compose.yml down -v

# 删除镜像
docker image rm bomcenter:0.3.0
```

</details>

## 安全说明

- **无内置账号，Docker 版默认不做鉴权**：所有能访问 `18086` 端口的人都能读写全部数据（含删除工程和物料）。请只部署在可信内网，并按需限制来源 IP。
- **MCP 令牌等同站点写权限**（可保存工程），请勿泄露；怀疑泄露时在「设置 → MCP 接入」轮换令牌，不用时关闭 MCP 开关。
- **公网暴露前**必须放在带认证的反向代理（如 Nginx Basic Auth / Authelia / 企业 SSO 网关）之后，并启用 HTTPS；建议保持容器端口只映射到内网地址或本机（如 `127.0.0.1:18086:8080`）再由反代转发。
- 上传大小默认限制 32 MB（`BOM_MAX_UPLOAD_MB`），单次只能上传一个文件；zip 解析有防 zip-bomb 的大小/条目限制（见 [docs/IMPORT_FORMATS.md](docs/IMPORT_FORMATS.md#限制与安全)）。文件类型按扩展名与内容（zip 魔数、文本探测）校验，暂存文件按 `BOM_STAGING_TTL_SECS` 过期清理。
- 服务以非 root 用户（UID/GID 10001，数字 UID）运行在容器内；请勿随意加 `privileged` 或挂载宿主 `/`。
- 接口不返回数据库内部错误细节（统一 `INTERNAL_ERROR` + "服务器内部错误，请查看服务日志"），排错请看容器日志。
- 文件在本机解析。默认开启的物料图片抓取会访问外部服务，离线部署可设置 `BOM_IMAGE_FETCH=0`。

## 开发与文档

后端使用 Rust、axum、SQLx 和 SQLite。前端使用 React、TypeScript、Ant Design 和 Vite，静态资源由同一个服务托管。

- [docs/API.md](docs/API.md) — HTTP API：端点、参数、请求/响应结构、错误码与 curl 示例
- [docs/DATA_MODEL.md](docs/DATA_MODEL.md) — SQLite 表结构、内置分类/属性、去重键、BOM 合并语义、读模型
- [docs/IMPORT_FORMATS.md](docs/IMPORT_FORMATS.md) — CSV / Excel / 嘉立创工程格式、字段映射、警告码与限制
- [docs/MCP.md](docs/MCP.md) — MCP 接口：端点、鉴权、协议、9 个工具的参数与返回、客户端配置、Prompt 模板

<details>
<summary><strong>仓库目录</strong></summary>

```
bomcenter/
├── Cargo.toml / Cargo.lock / VERSION   # Rust workspace、依赖锁、版本号（0.3.0）
├── crates/bomcenter/
│   ├── Cargo.toml
│   ├── migrations/0001_init.sql        # 基础表结构（启动时自动迁移）
│   ├── migrations/0002_stock_mcp_assets.sql  # 0.2.0：库存流水、工程状态、设置、工程图片资产
│   ├── migrations/0003_library_images_3d.sql # 入库标记、图片与 PCB 模型
│   ├── migrations/0004_unify_projects.sql    # 统一工程状态
│   ├── src/                            # api_types / config / db / domain / import / mcp / repo / routes / static_files ...
│   └── tests/                          # 集成测试
├── web/                                # React 前端（Vite，构建到 web/dist）
├── docker/
│   ├── Dockerfile                      # 多阶段构建：web -> server -> runtime（distroless，只拷贝编译产物）
│   ├── docker-compose.yml              # 开发/自建镜像（build + 端口 + 卷）
│   ├── docker-compose.deploy.yml       # 纯部署（无 build，供离线 docker load 后使用）
│   └── docker-compose.hub.yml          # 直接拉取 Docker Hub 镜像（wintsa/bomcenter:0.3.0）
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

</details>

<details>
<summary><strong>本地开发与测试</strong></summary>

**依赖**：Rust 工具链（stable，需能读取 `Cargo.lock`）与 Node.js 22+ / npm；可选 Docker 用于验证镜像。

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

</details>

[MIT 许可证](LICENSE) · © 2026 wintsa
