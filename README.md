<div align="center">
  <img src="web/public/favicon.svg" alt="" width="72" />
  <h1>BOM 配件库</h1>
  <p><strong>管理手头的元器件，核对下一块板子还缺什么。</strong></p>
  <p>
    <a href="VERSION"><img alt="版本 0.5.0" src="https://img.shields.io/badge/bomcenter-0.5.0-2563eb?style=flat-square" /></a>
    <a href="#部署与维护"><img alt="PostgreSQL 16 + pgvector" src="https://img.shields.io/badge/PostgreSQL_16-pgvector-336791?style=flat-square&amp;logo=postgresql&amp;logoColor=white" /></a>
    <a href="https://hub.docker.com/r/wintsa/bomcenter"><img alt="Docker Hub" src="https://img.shields.io/badge/Docker_Hub-wintsa%2Fbomcenter-0e7490?style=flat-square&amp;logo=docker&amp;logoColor=white" /></a>
    <a href="LICENSE"><img alt="MIT 许可证" src="https://img.shields.io/badge/License-MIT-15803d?style=flat-square" /></a>
  </p>
  <p>
    <a href="https://wintsa123.github.io/bomcenter/">官方网站与 Wiki</a> ·
    <a href="https://wintsa123.github.io/bomcenter/wiki/fnos.html">飞牛 fnOS 部署</a> ·
    <a href="https://wintsa123.github.io/bomcenter/wiki/docker.html">Docker 部署</a> ·
    <a href="#快速开始">快速开始</a> ·
    <a href="docs/IMPORT_FORMATS.md">导入格式</a> ·
    <a href="docs/MCP.md">MCP 接入</a> ·
    <a href="docs/API.md">API 文档</a>
  </p>
</div>

BOM 配件库是一个自托管的电子元器件库存与工程管理工具。导入 Excel、CSV 或 EDA 工程后，可以按位号核对用量、定位缺料，也可以从一颗元件反查用过它的所有工程。

**数据库采用 PostgreSQL 16**，默认启用 pgvector 和 pg_trgm。Docker Compose 会同时启动应用和数据库。

![环境监测主板的 BOM 明细，红色行标出短缺物料及缺口数量](docs/images/bom.png)

| [工程概览](docs/images/projects.png) | [PCB 三维预览](docs/images/pcb.png) |
| :---: | :---: |
| [![示例工程列表和缺料统计](docs/images/projects.png)](docs/images/projects.png) | [![环境监测主板的 Three.js 封装示意图](docs/images/pcb.png)](docs/images/pcb.png) |

## 快速开始

首次部署需要 Git、OpenSSL 和 Docker Compose v2。以下命令从 Docker Hub 拉取镜像并创建 PostgreSQL 数据卷。从 0.3.0 升级请先阅读[迁移指南](docs/MIGRATION.md)。

```bash
git clone https://github.com/wintsa123/bomcenter.git
cd bomcenter
umask 077
test -f docker/.env || echo "POSTGRES_PASSWORD=$(openssl rand -hex 32)" > docker/.env
docker compose --env-file docker/.env -f docker/docker-compose.hub.yml up -d --wait
```

打开 **[http://localhost:18086](http://localhost:18086)**。部署在 NAS 上时，将 `localhost` 换成 NAS 的局域网地址。

> [!IMPORTANT]
> 首次访问请在登录页自定用户名和密码，点击 **创建管理员并登录**。首位提交者将成为唯一管理员，请在受信任的网络中完成注册后再开放访问。详见[安全说明](#安全说明)。

## 使用说明

**先选导入入口。** 工程记录设计需要的物料，物料库记录手头的实物。导入设计文件不会自动增加库存。

| 手头有什么 | 从哪里开始 | 确认后会发生什么 |
| --- | --- | --- |
| 盘点表或工程文件 | 物料库 → 导入 BOM / 工程 → BOM 清单或工程文件 | 只取 BOM，按确认的数量累加入库，不创建工程 |
| 嘉立创、KiCad、Eagle、Altium 工程或设计 BOM | 工程 → 导入工程 | 生成工程明细，按库存标出缺料行 |
| 已有工程和一批到货的元件 | 工程 → BOM 入库，或物料库 → 导入 BOM / 工程 → 已有工程 | 勾选实际到货的物料，逐项填数量或按套数填充 |
| 已装配的板子 | 工程详情 → 装配扣减库存 | 扣减实物库存、写入流水并锁定 BOM，可撤销 |

**举个例子。** 手头有 100 颗 10 kΩ 电阻，两个待装配工程分别需要 60 颗和 50 颗。物料库仍显示 100 颗，两个工程都能看到 10 颗的缺口。装配第一个工程后，现有库存变为 40 颗，第二个工程仍缺 10 颗。

<details>
<summary><strong>导入表格和 EDA 工程</strong></summary>

### 导入 BOM（CSV / Excel）

物料库支持上传清单、工程文件或选择已有工程。输入套数自动填充每项数量，也可单独填写。留空、填 0 或取消勾选都会跳过该项。工程明细行可点「入库」单独补货。库存降到 0 后自动移出物料库，工程引用和流水保留。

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
- **不支持 `.eprj2` / `.eprj`**：请先在嘉立创 EDA 中导出为 `.epro2` 再上传。
- 无需列映射：器件（DEVICE）与原理图页上的位号（SCH_PAGE 的 COMPONENT）会自动合并成 BOM 行；器件自带 `Description`/`tags` 中的属性会自动抽取为物料属性；分类按标签和位号自动归类。解析结果同样可以预览，再选择新建/覆盖/合并工程。

### 导入 KiCad / Eagle / Altium 等 EDA 工程（0.5.0）

- **KiCad**：直接上传 `.kicad_pcb`、`.kicad_sch`，或打包的 `.zip`（含原理图 + PCB）。原理图给 BOM（Reference/Value/Footprint/MPN/LCSC Part 等属性），PCB 给板框（Edge.Cuts）与元件位置/封装尺寸用于 3D 预览；`.kicad_pcb` 单独上传时用 PCB 封装生成 BOM。
- **Eagle**：上传 `.sch`（BOM）或 `.brd`（BOM + 3D）或 `.zip`；封装名、焊盘尺寸与 layer 20 板框自动识别。
- **Altium**：上传 `.SchDoc`（BOM）或 `.PcbDoc`（BOM，无 3D 坐标）或工程 `.zip`；`.PcbDoc` 的 3D 需要配置 `kicad-cli` 转换器。
- **原生读取 BOM** 支持嘉立创标准版单页原理图或 PCB 源文件（`.json`）、KiCad 旧版与 gEDA 原理图（`.sch`）、LTspice（`.asc`）、Fritzing（`.fz` / `.fzz`）、IPC-2581 XML、KiCad 网表（S 表达式与 XML）和 PADS / Protel 网表（`.net` / `.tel` / `.ascnet`）。这些文件只提取器件清单，不生成图纸或三维装配。
- **其他格式**：OrCAD/Allegro（`.dsn`）、PADS（`.sch`/`.pcb`/`.asc`）、DipTrace、CADSTAR 等，服务器设置环境变量 `BOM_KICAD_CLI` 指向 KiCad 11+ 的 `kicad-cli` 即可自动转换导入；未配置时请先在原软件导出 BOM（CSV/Excel）导入。
- 导入预览会显示「可查看 3D」标记（有 PCB 数据时）；提交后工程详情页点「3D 预览」可拖动查看 PCB 三维示意（支持在线模型、可选 STEP 和估算封装）。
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
- **可用量** = 现有库存 − 已占用，可为负（超占/缺料）。物料库只展示实物库存大于 0 的记录，已被工程占满的实物仍然可见。
- **装配扣减**：工程详情页点「装配扣减」，按 BOM 用量从现有库存扣除并写流水；库存不足时默认整单拒绝并列出缺口（可勾选「允许扣成负数」强制扣减）；成功后工程变为「已扣减」，BOM 锁定不可改，也不再占用库存。
- **撤销扣减**：工程详情页点「撤销扣减」，按最近一次扣减批次恢复库存并解锁 BOM。
- 删除已扣减的工程**不会**自动返还库存，请先撤销扣减。

### 分类与属性

- 「分类与属性」页管理分类（名称、排序）和属性定义（名称、key、数据类型 text/number、单位、排序、是否可筛选）。
- 13 个内置分类按电子物料习惯预置：电阻、电容、电感/变压器、二极管/LED、晶体管/MOS、集成电路/模块、连接器、开关/按键、晶振/振荡器、传感器、射频/天线、保护器件、机电/其他。
- 8 个内置属性：耐压(v_rating)、容差(%)、温度系数、功率(W)、工作温度、最大额定电压(V)、额定电流(A)、阻抗(Ω)。属性 key 不可随意改；名称和单位可改。
- 导入或新建物料时，未识别的属性名会按「列名/描述字段名」自动注册为自定义属性（key 由英文名 slug 化，纯中文名用哈希生成），并根据样本值推断 text/number 与单位。

### 物料库与 BOM 编辑

- **物料库**勾选卡片后，底部浮窗显示本页全选、数量和批量操作。单项和批量删除均弹出确认框，显示将清零的数量。确认后清零库存并保留工程和流水。缩略图和工程物料详情共享图片缓存，加载期间或无图时显示型号。
- **工程标签**显示直接引用该物料的工程，以及数值和耐压均一致的其他工程。悬停可查看完整名单及匹配原因。规格匹配仅供查找，不参与库存扣减，装配前仍需核对封装等参数。
- **搜索** 支持空格组合，例如 `10μF 1206`。关键词必须全部命中，完整型号和料号优先，其余结果按 BM25 相关度排列。可改按库存或更新时间排序。
- **筛选与详情** 按分类、厂家、封装、所属工程和电气属性查找元件。打开卡片即可查看位号、用量和库存流水，也可以上传图片或调整库存。
- **工程**：在详情页通过「导入更新」更新 BOM，明细支持筛选、排序、查看和单项入库。单项只填件数，整份 BOM 可按套数填充。嘉立创工程按 PCB 文档匹配原图，缺图时从板框、走线、焊盘和位号生成预览。
- **图片缓存**：抓取成功的物料图片长期保存在 PostgreSQL。可在「设置 → 缓存 → 物料图片缓存」按抓取时间清除，保留手动上传的图片和工程图。
- **导出 CSV**：工程详情页可将当前 BOM 导出为 UTF-8（带 BOM）CSV，列顺序固定，可在 Excel/WPS 中直接打开。
- **筛选**：物料库顶部可按关键词、分类（横向标签）、厂商、封装、所属工程、库存状态（有可用 / 被占满 / 缺货 / 超占）、已用/未用，以及每个可筛选属性进行筛选（数值属性支持比较与区间）；统计区随全库数据联动更新（`/api/facets`）。

### 工程卡片与 BOM

点击卡片进入工程，长按拖动可调整顺序。松手后自动保存，其他设备刷新后也会看到新顺序。卡片上的「BOM 入库」、编辑和删除可以直接操作。删除工程需二次确认。

BOM 清单支持全屏查看。分类可按实际值多选。封装、厂家、装配和确认状态均可组合使用关键词和勾选，数量和库存按数字条件筛选。点击「退出全屏」可回到原布局，筛选条件会保留。

### 原理图与 PCB 预览

有图纸时优先打开「原理图 / PCB」，无图纸时直接显示「BOM 清单」。

点击带布线数据的嘉立创或 KiCad PCB 可打开只读查看器。悬停元件查看型号和封装，点击锁定后可在引脚列表中选择网络。放大到 300% 可查看焊盘的脚号、引脚名和网络名。标注始终从上往下排列。悬停或锁定网络时，查看器在位号和焊盘上方叠加同网走线及实际铺铜轮廓（含避空区），顶层为黄、底层为青、内层为粉。隐藏的铜层只显示选中的线路，解除高亮后恢复原来的图层选择。没接走线的回流孔只高亮当前孔，即使它属于 GND。引脚名来自嘉立创符号库或 KiCad 的 `pinfunction`，缺少数据时只展示已有内容。滚轮缩放，拖动平移，悬停查看位号、引脚和网络，点击锁定高亮。可以全屏查看、隐藏图层或切回原图。嘉立创规则拼板按行列和间距展开，BOM 仍按原文件统计。旋转、镜像拼板和工艺边可能无法完整还原。

旧版导入的嘉立创工程如果缺少 PCB 预览，可备份数据库后运行 `docker compose run --rm --no-deps bomcenter --repair-pcb-previews`。该命令使用已保存的 PCB 模型补图，保留现有图片和 BOM。

- 导入嘉立创 `.epro2` 工程时，包内的 `IMAGE/<docUuid>.webp`（原理图页、PCB 预览图）会被自动提取并随工程保存；导入向导第 2 步显示缩略图，第 3 步显示保存的图片数。
- 点击缩略图可全屏查看，支持左右切换、放大和下载。
- 图片限制：单张 ≤ 2MB、合计 ≤ 12MB、最多 30 张，超限跳过；支持 `webp`/`png`/`jpg`/`jpeg`。
- 嘉立创工程没有内置图片时，根据 SCH_PAGE 的线段、符号和文字生成 SVG 预览。复杂符号可能简化。
- **PCB 3D 预览**支持在嘉立创、KiCad、Eagle 工程包内选择不同 PCB，拖动旋转、滚轮缩放、右键平移。嘉立创模型按板框、焊盘、走线和孔位绘制。可加载单颗模型或装配 STEP，未匹配的元件按封装估算，压接触点保留焊盘。旧版仅存单板模型的工程需要重新导入源文件才能恢复更多图页和 PCB。

#### 没有立创料号时如何找图片和模型

打开物料详情、加载图片或预览 3D 时，服务端按需查询 JLCPCB 元件目录。系统结合型号、品牌、封装、数值、耐压和精度检查候选，只自动关联有充分依据的唯一结果。BM25 和型号字符相似度用于候选排序。多个候选或规格冲突时可手动确认。

在 **设置 → 元器件匹配** 选择物料库或工程，找到元件后可以选用候选、指定料号、取消关联或重新匹配。关联保存在当前实例的物料记录里，所有使用该物料的工程共享结果，原 BOM 料号保持不变。也可以在物料详情上传图片或单颗 STEP（最大 8 MB）。

#### 在线模型与缓存

3D 预览优先使用手动上传的 STEP，其次读取 KiCad 工程包内的模型和显式引用的标准库模型，再尝试嘉立创。缺少准确模型时，可用常见 KiCad 封装、已配置的装配 STEP 或几何估算。通用封装只供外观参考，需自行核对尺寸和引脚方向。纯 BOM 缺少板框和坐标，无法还原整板。

在线查询可能发送型号、规格、料号、模型编号或标准库文件路径。工程包留在服务器。离线使用请同时设置 `BOM_MODEL_FETCH=0` 和 `BOM_IMAGE_FETCH=0`。

KiCad 标准模型按需从 [KiCad 官方库](https://gitlab.com/kicad/libraries/kicad-packages3D) 或其 GitHub 镜像下载，使用时请遵循[库许可及例外](https://www.kicad.org/libraries/license/)。浏览器通过 [occt-import-js](https://github.com/kovacsv/occt-import-js) 在后台解析 STEP，许可文件随前端发布。


打开 3D 预览后，页面在模型加载完成前显示加载提示。服务端按原始或匹配的立创料号查询嘉立创模型。无需在客户端安装嘉立创或准备 STEP 文件。

1. 访问 `https://lceda.cn/api/products/{料号}/components?version=6.4.19.5`，从封装的 `outline3D` 记录读取模型编号。
2. 访问 `https://modules.lceda.cn/3dmodel/{模型编号}` 下载 OBJ。请求只携带料号或模型编号，工程文件留在服务器。
3. 下载成功后长期保存在数据卷的 `easyeda/`。在 **设置 → 缓存 → 3D 模型缓存** 中可选择清除 7、30、90、180、365 天前的模型或全部清空。确认后只删除下载的模型，保留手动配置的 STEP、工程图和物料图片。下次打开时按需重新下载。

旧版 KiCad 工程需要保存已填充的铜区并重新导入，才能显示铺铜。旧工程如缺少引脚、拼板或料号数据，需要用原文件导入更新。第三方服务不可用或料号无匹配时，预览仍可使用已有缓存、可选 STEP 或估算封装。

#### 可选配置嘉立创 STEP 封装

仅在本机处理自己信任的嘉立创装配 STEP。文件需与工程首块单板的坐标、位号和封装相符。以下命令在仓库根目录执行，按实际情况填写工程编号和文件名。

```bash
id=4
work=$(mktemp -d)
npm install --prefix "$work" occt-import-js@0.0.23
# 在已登录的浏览器打开下方地址，将结果另存为 $work/board.json
echo "http://localhost:18086/api/projects/$id/board3d"
echo "$work/board.json"
NODE_PATH="$work/node_modules" node scripts/step-models.cjs assembly.step "$work/board.json" "$work/$id.json"
mkdir "$work/models"
cp "$work/$id.json" "$work/models/"
docker cp "$work/models" bomcenter:/data/
```

模型保存在数据卷的 `models/<工程编号>.json`。备份时一并保存该目录。转换脚本提取顶面封装，颜色按材质近似。工程更换设计后需重新转换或移走旧文件。

</details>

<details>
<summary><strong>MCP 接入与筛选参数</strong></summary>

### 给 AI 用的 MCP 接口

在「设置 → MCP 接入」里打开服务并生成令牌后，外部 AI（Claude Desktop、Cursor、Codex 等）即可通过 `POST http://<站点>/mcp` 使用 9 个工具查询库存、校验新 BOM、找替代料，并把新 BOM 保存为工程（不扣库存、不创建新物料）。客户端配置样例、Prompt 模板、工具参数与返回结构见 [docs/MCP.md](docs/MCP.md)。

### 筛选参数速查

`GET /api/parts` 支持 `q`、`category_id`、`manufacturer`、`package`、`project_id`、`used`、`unused`、`stock`（`in`/`low`/`out`/`over`/`all`）、`include_unavailable`、`in_stock`、`attr`、`sort`（含 `available`/`stock`/`reserved`）、`order`、`page`、`page_size`。0.5.0：默认只列已入库（`in_library=true`）且可用量 > 0 的物料；传 `stock=all` 或 `include_unavailable=true` 可包含可用量 ≤ 0 的物料。`attr` 的格式与运算完整说明见 [docs/API.md](docs/API.md#get-apiparts)。

</details>

## 部署与维护

| 服务 | 镜像 | 持久化 |
| --- | --- | --- |
| 应用 | `wintsa/bomcenter:0.5.0` | `bomcenter_bomcenter-data` 保存上传暂存 |
| 数据库 | `pgvector/pgvector:pg16` | `bomcenter_postgres-data` 保存物料、库存、工程、图片和设置 |

数据库仅在 Compose 网络内开放。应用启动时启用 `vector` 和 `pg_trgm` 扩展。物料库搜索使用 PostgreSQL 的三元组索引和 BM25 排序，无需外部嵌入模型。自建数据库时提供 `DATABASE_URL`，提前安装这两个扩展。

**从源码构建**时沿用快速开始中的 `docker/.env`。请保管好密码文件，切勿重新生成后覆盖已有密码。

```bash
docker compose --env-file docker/.env -f docker/docker-compose.yml up -d --build --wait
curl -fsS http://localhost:18086/api/health
```

### 指定宿主机目录

在 Compose 使用的 `.env` 中按需增加以下变量，每一项均可独立省略。示例为新部署使用的绝对路径。

```dotenv
BOM_IMAGE_CACHE_DIR=/vol1/docker/bomcenter/images
BOM_MODEL_CACHE_DIR=/vol1/docker/bomcenter/models
BOM_POSTGRES_DIR=/vol1/docker/bomcenter/postgres
```

- 图片和模型使用独立专用目录，提前创建并授予容器用户 `10001:10001` 读写权限。清理缓存会删除这些目录中符合缓存命名规则的文件。
- 配置图片目录后，新下载的物料图片存到文件。元数据、用户上传和原有数据库图片仍保存在 PostgreSQL。目录写入失败时回退到数据库。默认全部图片存入数据库。
- 模型目录存放自动下载的嘉立创 OBJ 和 KiCad STEP 文件。默认位置是应用数据卷中的 `/data/easyeda`。工程自带模型仍留在原位置。
- 数据库默认沿用原有命名卷。**更改数据库目录不会自动迁移数据**。旧实例请先备份，停机后迁移或还原，再切换目录。空目录会初始化新库。不要让两个实例同时写同一目录。

### 飞牛桌面入口与自动构建
当前 FPK 使用独立包名 `bomcenter`。安装时由 fnOS 的 Docker 项目资源安装所需 Docker 环境、拉取 BOMCenter 与 PostgreSQL 镜像并启动 Compose。数据保存在 Docker 持久化卷，桌面入口连接本机 18086 端口。数据卷在容器重启和应用升级后继续使用。卸载后的卷保留行为需在目标 fnOS 版本上确认，重要数据建议定期备份。展示截图见 `screenshots/bomcenter-1920x1080.png`。 FPK 0.5.3 使用 Compose 默认数据库密码，安装阶段不执行需要访问应用目录的自定义脚本，避免 Docker 项目初始化时权限错误。


FPK 只打开 NAS 本机的 HTTP 18086 端口，请先部署 Docker。入口仅管理员可见，卸载不会停止容器。签名时在仓库根目录运行以下命令，证书和私钥放在仓库外。

```bash
mkdir -p dist
(cd dist && fnpack build -d ../fpk --cert ../../developer.crt --key ../../developer.key)
```

推送到 `main` 或手动触发 GitHub Actions 时，分别在原生 AMD64 和 ARM64 运行器上构建应用镜像。两份镜像压缩包保留 14 天，可用 `docker load` 导入。为仓库配置具有推送权限的 Actions Secret `DOCKERHUB_TOKEN` 后，主分支构建成功会发布 `wintsa/bomcenter` 的版本标签和 `latest` 双架构清单。

### 迁移旧版数据

从 0.3.0 升级时，先按[旧版数据库迁移指南](docs/MIGRATION.md)备份并迁移数据。直接启动新版会连接新建的 PostgreSQL 库，旧数据不会自动导入。

### 数据备份与离线部署

```bash
umask 077
docker compose -f docker/docker-compose.yml exec -T db pg_dump -U bomcenter -Fc bomcenter > bomcenter.dump
```

恢复到空库时用 `pg_restore -U bomcenter -d bomcenter --exit-on-error` 读取备份。备份包含设置中的令牌，请限制文件权限。不要使用 `down -v` 卸载需要保留数据的实例。

运行 `scripts/build-docker.sh` 可生成离线包。将 `dist/` 中的镜像压缩包、校验文件、Compose 和说明复制到目标机，按说明导入应用和数据库镜像。请单独管理目标机的 `.env`。

<details>
<summary><strong>环境变量、健康检查、日志与升级</strong></summary>

### 环境变量

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `POSTGRES_PASSWORD` | Compose 必填 | 保存在 `docker/.env`，用于初始化数据库并生成应用连接地址 |
| `DATABASE_URL` | Compose 自动配置 | 本地运行需提供 PostgreSQL 连接地址，如 `postgresql://用户:密码@主机:5432/bomcenter` |
| `BOM_BIND` | `127.0.0.1:8787` | TCP 监听地址。Docker 镜像固定设为 `0.0.0.0:8080`，Compose 映射到宿主机 `18086` |
| `BOM_DATA_DIR` | `data`（本地）/ `/data`（Docker） | 导入暂存、模型缓存与可选 STEP 数据目录 |
| `BOM_WEB_DIR` | `web/dist`（本地）/ `/app/www`（Docker） | 前端构建产物目录 |
| `BOM_LOG` | `info,bomcenter=info,tower_http=info` | `tracing_subscriber` 的 EnvFilter 过滤串（如 `debug`、`info,bomcenter=debug`）。**设置了 `RUST_LOG` 时以 `RUST_LOG` 为准** |
| `BOM_MAX_UPLOAD_MB` | `32` | 单次上传文件大小上限（MB），非正数或非法值回退默认值 |
| `BOM_STAGING_TTL_SECS` | `86400` | 导入暂存文件保留秒数（24 小时），非法值回退默认值 |
| `BOM_MODEL_FETCH` | `1` | 设为 `0` 关闭在线模型下载，保留缓存读取 |
| `BOM_MODEL_PROXY` | 空 | 在线模型下载使用的代理地址 |
| `BOM_IMAGE_FETCH` | `1`（默认，开启）/`0`（关闭外网抓取） | 0.5.0：是否允许从 LCSC/JLCPCB 抓取物料图片（离线/内网环境可关闭） |
| `BOM_KICAD_CLI` | 可选的 `kicad-cli` 路径；`off`/`false` 禁用 | 0.5.0：外部 KiCad 11+ 命令行转换器（OrCAD/PADS/DipTrace/CADSTAR 等格式）；未设置时依次查找 `/opt/kicad/bin`、`/usr/bin`、`/usr/local/bin` 与 PATH |
| `BOM_BASE_PATH` | 空 | 部署在子路径时的网关前缀（如 `/app/bomcenter`），Docker 默认留空 |
| `BOM_VERSION` | 编译时的 crate 版本（`0.5.0`） | `/api/health` 返回的 `version` 字段 |
| `BOM_SOCKET` | 未设置 | 设置后改为只监听 Unix Socket（供网关转发）；Docker 不使用 |
| `BOM_HEALTHCHECK_ADDR` | 未设置 | 仅 `--healthcheck` 使用：覆盖探测地址（`host:port`）；默认取 `BOM_BIND` 的端口并走 `127.0.0.1` |
| `TZ` | `Asia/Shanghai`（Compose 中设置） | 仅影响日志时间等本地时间显示；distroless 镜像自带 `zoneinfo`（`/usr/share/zoneinfo`） |

Compose 文件里已写入 `BOM_BIND=0.0.0.0:8080`、`BOM_DATA_DIR=/data`、`BOM_WEB_DIR=/app/www`、`BOM_LOG=info`、`TZ=Asia/Shanghai`；需要调整时改 `docker/docker-compose.yml` 的 `environment`。

### 健康检查

- `GET /api/health` 返回 `{"status":"ok","version":"0.5.0","time":"<RFC3339>"}`。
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

- 容器内**没有 shell / curl / 包管理器**：`docker exec -it bomcenter sh` 不可用，排错请看 `docker logs`，健康检查用二进制自带的 `--healthcheck`（见[健康检查](#健康检查)）。
- 容器以 **UID/GID 10001** 运行（distroless 的 `/etc/passwd` 里没有该用户，直接用数字 UID）；已有数据卷里的文件属主就是 10001，所以从 0.2.0 升级不需要改卷权限。
- 若需要自行验证镜像里没有源码：`docker export $(docker create bomcenter:0.5.0) | tar -t | grep -E '\.(rs|ts|tsx|map|toml|lock)$'`（应无输出）。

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
docker image rm bomcenter:0.5.0
```

</details>

## 安全说明

- **单管理员登录**。从 0.4.5 升级时，未改密的默认账号将回到首次注册状态，已改密的账号保留原登录方式。密码使用 PBKDF2-HMAC-SHA256 加盐保存。登录有效期为 7 天，修改密码后所有会话立即失效。请限制访问范围并使用 HTTPS。
- **MCP 令牌等同站点写权限**（可保存工程），请勿泄露；怀疑泄露时在「设置 → MCP 接入」轮换令牌，不用时关闭 MCP 开关。
- **公网暴露前**必须放在带认证的反向代理（如 Nginx Basic Auth / Authelia / 企业 SSO 网关）之后，并启用 HTTPS；建议保持容器端口只映射到内网地址或本机（如 `127.0.0.1:18086:8080`）再由反代转发。
- 上传大小默认限制 32 MB（`BOM_MAX_UPLOAD_MB`），单次只能上传一个文件；zip 解析有防 zip-bomb 的大小/条目限制（见 [docs/IMPORT_FORMATS.md](docs/IMPORT_FORMATS.md#限制与安全)）。文件类型按扩展名与内容（zip 魔数、文本探测）校验，暂存文件按 `BOM_STAGING_TTL_SECS` 过期清理。
- 服务以非 root 用户（UID/GID 10001，数字 UID）运行在容器内；请勿随意加 `privileged` 或挂载宿主 `/`。
- 接口不返回数据库内部错误细节（统一 `INTERNAL_ERROR` + "服务器内部错误，请查看服务日志"），排错请看容器日志。
- 文件在本机解析。物料图片和 3D 模型默认会访问外部服务，离线部署可设置 `BOM_IMAGE_FETCH=0` 和 `BOM_MODEL_FETCH=0`。

## 开发与文档

本地开发需配置 `DATABASE_URL`。运行测试请设置独立的 `TEST_DATABASE_URL`，每个集成测试会创建独立 schema，完成后可销毁测试库。

后端使用 Rust、axum、SQLx 和 PostgreSQL。前端使用 React、TypeScript、Ant Design 和 Vite，静态资源由同一个服务托管。

- [docs/API.md](docs/API.md) — HTTP API：端点、参数、请求/响应结构、错误码与 curl 示例
- [docs/DATA_MODEL.md](docs/DATA_MODEL.md) — PostgreSQL 表结构、内置分类/属性、去重键、BOM 合并语义、读模型
- [docs/IMPORT_FORMATS.md](docs/IMPORT_FORMATS.md) — CSV / Excel / 嘉立创工程格式、字段映射、警告码与限制
- [docs/MCP.md](docs/MCP.md) — MCP 接口：端点、鉴权、协议、9 个工具的参数与返回、客户端配置、Prompt 模板

<details>
<summary><strong>仓库目录</strong></summary>

```
bomcenter/
├── Cargo.toml / Cargo.lock / VERSION   # Rust workspace、依赖锁、版本号（0.5.0）
├── crates/bomcenter/
│   ├── Cargo.toml
│   ├── migrations/0001_postgres.sql    # PostgreSQL 初始表结构
│   ├── src/                            # api_types / config / db / domain / import / mcp / repo / routes / static_files ...
│   └── tests/                          # 集成测试
├── web/                                # React 前端（Vite，构建到 web/dist）
├── docker/
│   ├── Dockerfile                      # 多阶段构建：web -> server -> runtime（distroless，只拷贝编译产物）
│   ├── docker-compose.yml              # 开发/自建镜像（build + 端口 + 卷）
│   ├── docker-compose.deploy.yml       # 纯部署（无 build，供离线 docker load 后使用）
│   └── docker-compose.hub.yml          # 直接拉取 Docker Hub 镜像（wintsa/bomcenter:0.5.0）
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
docker compose -f docker/docker-compose.yml config -q
docker compose -f docker/docker-compose.deploy.yml config -q

# 镜像构建（需要能拉取/已有基础镜像）
scripts/build-docker.sh --no-save
```

本地运行时可用的额外环境变量：`BOM_MAX_UPLOAD_MB`（默认 32）、`BOM_STAGING_TTL_SECS`（默认 86400）、`BOM_BASE_PATH`（留空）、`BOM_LOG`（如 `debug`）；默认值见[环境变量](#环境变量)表。

</details>

[MIT 许可证](LICENSE) · © 2026 wintsa
