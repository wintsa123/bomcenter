# 导入格式与字段映射

导入入口：`POST /api/import/preview`（上传/切换预览）+ `POST /api/import/commit`（提交）。
前端「导入 BOM / 嘉立创工程」向导按“上传 → 预览与确认 → 完成”三步调用这两个接口；所有解析都在本机完成，不访问外网。

## 1. 支持的输入

| 输入 | 识别方式 | 处理 |
| --- | --- | --- |
| CSV / TSV / TXT | 扩展名或文本内容；首行自动探测分隔符（`,` / `;` / Tab） | 编码自动识别：UTF-8（可带 BOM）优先，失败时用 `chardetng` 探测后以 GBK/GB18030 解码；`csv` crate 处理引号、转义与引号内换行 |
| XLSX / XLSM | 扩展名 + ZIP 魔数（含 `xl/workbook.xml`） | `calamine` 读取全部工作表 |
| XLS | 扩展名 | `calamine` |
| XLSB | 扩展名 | `calamine` |
| ODS | 扩展名 | `calamine` |
| `.epro2` | ZIP 容器 | 读 `project2.json` 与 `*.epru` 记录流（详见 3.1） |
| `.epro` / `.zip` | ZIP 容器 | 扫描内部 `*.epru`、`*.esch`、`*.esch2` 等记录流文件；若是含 `xl/workbook.xml` 的 ZIP 则按表格处理 |
| `.esch` / `.esch2` | 单文本文件 | 直接按记录流解析（整页文件或多文档流均可） |
| `.eprj3` | 上传的 ZIP 文件夹 | 扫描 `*.esch2` 按记录流解析（best-effort） |
| `.eprj` / `.eprj2` | SQLite 文件头 `SQLite format 3\0` | **不支持**，返回 `415 UNSUPPORTED_EPRJ2`；请在嘉立创 EDA 专业版中另存/导出为 `.epro2` |

> 空文件、损坏文件、无法识别的格式返回 `400 INVALID_FILE`。上传上限由 `BOM_MAX_UPLOAD_MB` 控制（默认 32MB）。

## 2. 表格类（CSV / Excel）

### 2.1 表头与工作表

- **工作表选择**：遍历全部工作表，按表头别名命中数与 BOM 行占比评分，默认选得分最高者；也可在预览中通过 `sheet` 切换。
- **表头行探测**：扫描前 10 个非空行，选别名命中最多的一行（至少命中 1 个；没有命中则取首个非空行）。可通过 `header_row` 指定（0 基）。
- **忽略列**：表头为 `序号`、`No`、`No.`、`编号`、`Index` 的列默认不映射、也不作为属性导入。

### 2.2 字段映射（`mapping`）

每个目标字段对应一个 0 基列索引，未映射为 `null`：

| 字段 | 含义 | 内置别名（不区分大小写、忽略空白） |
| --- | --- | --- |
| `designator` | 位号 | 位号、Designator、RefDes、Reference、位号(RefDes) |
| `qty` | 数量/用量 | 数量、用量、Qty、Quantity、单片用量、数量(PCS) |
| `value` | 数值或型号 | 数值或型号、数值、Value、Comment、参数、型号值 |
| `package` | 封装 | 封装、Footprint、Package、封装规格 |
| `mpn` | 厂家型号 | 厂家型号、制造商型号、MPN、Manufacturer Part、Manufacturer Part Number、型号 |
| `manufacturer` | 品牌/厂家 | 厂家、品牌、Manufacturer、Brand、制造商 |
| `supplier` | 供应商 | 供应商、Supplier |
| `supplier_part` | 立创料号/供应商料号 | 立创料号、立创编码、供应商料号、Supplier Part、LCSC Part、LCSC、商品编号 |
| `assembly` | 装配状态 | 装配、Assembly、贴片状态 |
| `confirm_status` | 确认状态 | 确认状态、状态、Status |
| `note` | 备注 | 备注、Remark、Notes、Note |
| `description` | 描述 | 描述、Description、规格描述 |
| `datasheet_url` | 数据手册链接 | 数据手册、Datasheet、数据手册链接 |
| `category` | 分类 | 分类、类别、Category |

- 预览返回建议 `mapping`（按别名匹配；`value` 优先于 `comment` 等）。用户可改任意映射，也可在 JSON 预览时传 `mapping` 覆盖。
- `attribute_columns`：额外作为属性保存的列索引数组（用表头名作为属性名）。缺省 = 所有未被 `mapping` 使用且不是忽略列的列。

### 2.3 行归一化

- 跳过全空行；跳过 `designator` / `value` / `mpn` / `supplier_part` 全部为空的行。
- 字段全部 trim；`supplier_part` 去空白转大写；`designators` 按 2.4 规范化。
- `qty`：解析整数（去空白，允许 `pcs`/`个`/`PCS` 后缀、`3.0` 视作 3）。若 qty 缺失/非法 → 取位号个数；若位号也为空 → 1。若 qty 列存在但与位号个数不一致 → `QTY_MISMATCH` 警告，以数量列为准。
- `category`：`domain::category::infer_category(显式分类列, [], designator, "{value} {description}")`，结果写入 `PreviewRow.category`（内置分类名）。
- 属性：
  1. `attribute_columns` 每列（标签=表头名，值=trim 非空）；
  2. 从 `value` + `description` 文本用 `domain::attr::extract_from_text` 补充（耐压、容差、功率、温度系数等，见 4.3）；
  3. 已存在的同 key 属性不覆盖；标签统一为规范显示名（内置属性用中文规范名，未知用原表头）。

### 2.4 位号规则

- 分隔符：`,`、`，`、`;`、`；`、`、`、`|`、空白（含全角空格）。
- 支持区间展开：`C1-C3` → `C1,C2,C3`、`R1~R5`、`C1-3`（前后缀一致；区间最多展开 500 个；起止颠倒视为普通 token）。
- 统一转大写；去重；按自然顺序排序（`C1,C2,C10`）；最终以英文逗号连接。

## 3. 嘉立创工程文件

### 3.1 记录流

嘉立创专业版的 `.epru`/`.esch`/`.esch2` 都是逐行记录流：

```
{"type":"DOCHEAD","ticket":1}||{"docType":"SCH_PAGE","uuid":"..."}|
{"type":"COMPONENT","id":"..."}||{...}|
{"type":"ATTR","id":"..."}||{"parentId":"<component id>","key":"Designator","value":"C1" ...}|
```

解析：按行读取；用第一个 `||` 拆成 header/body；body 去掉末尾 `|` 后 JSON 解析；`DOCHEAD` 开始新文档（`docType` + `uuid`）；其余记录按 `type` 分组。

### 3.2 `.epro2` 流程

1. 从 ZIP 读取 `project2.json` → `title` 作为建议工程名；读取 `*.epru` 记录流。
2. 收集 `docType=DEVICE` 的 `META`：`attributes` 对象、`tags` 数组、`title`。
3. 遍历 `docType=SCH_PAGE`：
   - `COMPONENT` 记录（header.id 为组件 id）；
   - `ATTR` 记录按 `body.parentId == 组件 id` 关联；
   - 取 DEVICE 的 `uuid`（实例 `Device` 属性，或 `COMPONENT.attrs.DeviceName` JSON 中的 `uuid`）；
   - 合并属性：**DEVICE 的 attributes 为底，实例 ATTR 的非空值覆盖**；
   - 跳过没有 `Designator`（或位号含 `?` 占位）的器件（如图框/电源符号）；
   - `Add into BOM` 为 `no`（忽略大小写）→ DNP，跳过并产生 `DNP_SKIPPED` 警告。
4. 字段映射：
   - `value` ← `Value`（空则 `DeviceName.name`，再空则 `partId` 去掉 `.xxx` 后缀）；
   - `package` ← `Supplier Footprint`（空则 `Footprint`，排除 32 位十六进制内部 id）；
   - `mpn` ← `Manufacturer Part`；`manufacturer` ← `Manufacturer`；`supplier` ← `Supplier`；`supplier_part` ← `Supplier Part`；
   - `description` ← `Description`（空则 `LCSC Part Name`）；`datasheet_url` ← `Datasheet`；
   - `category` ← 标签优先（DEVICE `tags` 从具体到宽泛逆序匹配），其次位号前缀，其次文本关键词，兜底「机电/其他」。
5. 规格属性：合并属性中除内部键外的所有键值进入 `attributes`（按规范 key 去重、保留首个非空）。**忽略的内部键**包括：Designator、Value、Footprint、FootprintName、Symbol、SymbolName、Name、Device、Unique ID、Add into BOM、Convert to PCB、PCB Layer、Reuse Block、Group ID、Channel ID、3D Model*、Supplier、Supplier Part、Supplier Footprint、Manufacturer、Manufacturer Part、LCSC Part Name、JLCPCB Part Class、Datasheet、Description、Footprints、Devices、Footprint Verification。空值、`-`、`N/A` 跳过。
6. 同型号合并：候选身份键优先 `supplier_part`（`lcsc:<C号>`），其次 `mpn+package`，其次 `value+package+manufacturer`；同组 BOM 行的位号合并、数量=位号个数（多位号行相加）、属性取首个非空、描述/分类取首个非空。
7. 统计：`row_count`=合并前器件数；`groups`=合并后 BOM 行数；`designator_count`=唯一位号数；`total_qty`=数量合计。`items` 最多 200 行，其余只计入统计。
8. **图片资产（0.2.0）**：扫描 ZIP 中的 `IMAGE/<docUuid>.<ext>`（`webp`/`png`/`jpg`/`jpeg`）条目；用记录流的 `DOCHEAD`（`docType` + `uuid`）与紧随其后的 `META.title` 建立 `uuid → (docType, title)` 映射：
   - `SCH_PAGE`、`SCH` → `kind=schematic`；`PCB` → `kind=pcb`；`PANEL` → `kind=panel`；其它 → `kind=other`；
   - `name` 取 `META.title`，缺失时回退为 `原理图 <uuid 前 8 位>` / `PCB <uuid 前 8 位>` / `图片 <uuid 前 8 位>`；
   - 图片尺寸由文件头解析（PNG IHDR、JPEG SOF、WebP VP8/VP8L/VP8X），解析失败则为 `null`；
   - 限制：单张 ≤ 2MB、合计 ≤ 12MB、最多 30 张，超限的图片**跳过**（不报错、不影响 BOM 导入）；
   - 图片字节暂存到 `<BOM_DATA_DIR>/staging/<token>.assets/<key>`，`PreviewResponse.assets` 返回元数据，`GET /api/import/preview-asset/{token}/{key}` 读取；`commit` 写入 `project_assets`（`create`/`replace` 全量写入、`replace` 先清空旧资产、`merge` 按 `doc_uuid` 覆盖同名否则追加），响应 `assets_saved` 为写入数量；提交成功后删除暂存 JSON 与资产目录。
   - 没有 `IMAGE/` 条目的工程（旧 `.epro`、仅原理图未保存 PCB 的工程）不产生资产，导入照常成功。

实测参考：真实嘉立创工程 `.epro2` 得到 36 个参与 BOM 的位号 / 26 组（R9 标记 `Add into BOM=no` 被跳过），可完整带出 `耐压 50V`、`容差 ±10%`、`温度系数 X5R` 等属性；同工程导出的 BOM CSV 为 27 行 / 37 位号（含不装的 R9）。

### 3.3 `.epro` / 任意 ZIP / 单 `.esch` / `.esch2`

- ZIP：按条目名收集 `.epru`、`.esch`、`.esch2`；含 `.epru` 走 `.epro2` 逻辑；否则把各 `.esch*` 的记录流依次解析并汇总（有 DEVICE 文档则合并属性，否则只用实例属性）；`project2.json` 存在则用其 `title` 作建议工程名，否则用上传文件名去后缀。
- 单个 `.esch`/`.esch2`：文件必须形如 `{json}||{json}|` 的文本流；不含有效记录 → `400 INVALID_FILE`；建议工程名取文件名去后缀。
- `.eprj3` 文件夹打成 ZIP 上传：扫描 `*.esch2` 解析；若缺少 DEVICE 元数据则只得到实例属性，不报错。
- ZIP 安全：不解压到磁盘、逐条读取；条目数 ≤ 500、解压总字节 ≤ 200MB；记录流总行数 ≤ 200,000。
- 旧版 SQLite 工程 `.eprj2`/`.eprj`：返回 `415 UNSUPPORTED_EPRJ2`。

## 4. 属性

### 4.1 内置属性与键

| key | 显示名 | 类型 | 单位 | 说明 |
| --- | --- | --- | --- | --- |
| `voltage_rating` | 耐压 | number | V | `Voltage Rating` / `额定电压` / `耐压` / `工作电压` |
| `tolerance` | 容差 | number | % | `Tolerance` / `精度` / `容差` / `误差` |
| `tempco` | 温度系数 | text | — | `Temperature Coefficient` / `温度系数` / `温漂`；介质代码如 X5R/X7R |
| `power` | 功率 | number | W | `Power(Watts)` / `功率` / `额定功率` |
| `operating_temp` | 工作温度 | text | — | `Operating Temperature (Range)` / `工作温度` |
| `rated_voltage_max` | 最大额定电压 | number | V | `Rated Voltage (Max)` |
| `rated_current` | 额定电流 | number | A | `Rated Current` / `额定电流` |
| `impedance` | 阻抗 | number | Ω | `Impedance` / `阻抗` |

其余属性：英文名 slug 化为 key（如 `Connector Type` → `connector_type`）；纯中文或无法生成 slug 时 key = `a_<fnv1a_8位>`；显示名保留原列名/属性名（内置属性使用规范中文名）。

### 4.2 数值解析（`value_num`）

- 支持单位族：电压 V（mV/kV 换算到 V）、电流 A（uA/mA 到 A）、电阻 Ω（mΩ/kΩ/MΩ 到 Ω）、电容 F（pF/nF/uF/mF 到 F）、电感 H（nH/uH/mH 到 H）、功率 W（mW/kW 到 W）、频率 Hz（kHz/MHz/GHz 到 Hz）、百分比 %（`±1%` → 1）。
- 支持 `0.1W`、`5.1kΩ`、`100nF` 等；`-40℃~+85℃`、`±100ppm/℃`、`X5R` 等保留文本且 `value_num = NULL`。
- 属性定义为 number 时按定义的 `unit` 解析；单位不匹配或无法解析 → `value_num = NULL`（保留文本，不报错）。
- 未知属性在导入/注册时依据样本值自动判断：带可识别单位的数值 → number 并记录单位；纯数字 → number（单位空）；否则 text。

### 4.3 文本抽取（仅补充缺失属性，不覆盖已有）

从 `Value` / `Description` / `LCSC Part Name` 中：

- 显式键值：`容值:10uF;精度:±10%;额定电压:50V;温度系数:X5R;` → 只抽取内置属性（容值/阻值等不进属性，仍保留在 `value` 文本中）。
- 文本正则（带边界检查）：`50V`/`16V`/`100mV` → 耐压；`±10%` → 容差；`125mW`/`0.1W` → 功率；`X5R/X7R/X7S/X6S/Y5V/NP0/C0G/NPO` → 温度系数。`0805W8F...` 这类型号文本不会被误判为功率。

## 5. 去重与合并

- 去重键（物料）：`supplier_part` 非空 → `lcsc:<大写C号>`；否则 `mpn` 非空 → `mpn:<mpn 小写>|<封装 小写>`；否则 `value` 非空 → `val:<value>|<封装>|<品牌>|<分类 id>`；否则临时 `tmp:<uuid>`。
- 复用已有物料时只补齐空字段、只添加缺失属性（已有属性值冲突 → `ATTR_CONFLICT`，保留库中值）；更新了内容才计 `parts_updated`。
- 工程内同物料合并：位号并集（自然排序）、数量相加、备注非空去重后以 `；` 拼接、装配/确认状态保留首个非空值（冲突 → `LINE_FIELD_CONFLICT`）。
- 三种提交模式：`create` / `replace` / `merge`（见 API 文档）。`replace` 与 `merge` 不改目标工程名；`description` 仅在非空时更新。
- 0.2.0：`create` 可带 `as_draft=true` 新建为草稿工程（`status=draft`，不占用库存）；`replace`/`merge` 保持目标工程原状态；目标工程已装配扣减库存时 `replace`/`merge` 返回 `409 PROJECT_CONSUMED`（需先在网页端撤销扣减）。

## 6. 限制与安全

| 项目 | 限制 |
| --- | --- |
| 上传大小 | `BOM_MAX_UPLOAD_MB`，默认 32MB |
| 行数 / 列数 / 工作表数 | 20,000 行 / 100 列 / 20 个工作表（`TOO_MANY_ROWS` / `TOO_MANY_COLUMNS` / `TOO_MANY_SHEETS`） |
| 记录流行数 | 200,000 行（`TOO_MANY_LINES`） |
| ZIP | 条目 ≤ 500、解压总字节 ≤ 200MB；不落盘解压 |
| 导入暂存 | `<BOM_DATA_DIR>/staging/<token>.json`，默认 24 小时过期（`BOM_STAGING_TTL_SECS`）；提交成功后立即删除 |
| 导入暂存资产 | `<BOM_DATA_DIR>/staging/<token>.assets/`，随 token 一起过期/删除；单张 ≤ 2MB、合计 ≤ 12MB、最多 30 张，超限跳过 |
| token | 必须是合法 UUID；不存在/过期 → `TOKEN_EXPIRED`，非法格式 → `INVALID_TOKEN`（不接受路径字符） |

## 7. 典型流程

1. `POST /api/import/preview`（multipart）→ 返回 `token`、建议映射与预览。
2. 需要调整：`POST /api/import/preview`（JSON，带 token）切换 `sheet`/`header_row`/`mapping`/`attribute_columns`。
3. `POST /api/import/commit` → 得到 `project_id` 与统计。
4. 前端跳转工程详情，物料库立即可按新属性筛选。
5. 嘉立创工程：工程详情页直接显示提取到的原理图页 / PCB 预览图，点击可全屏查看；导入向导第 2 步可看到缩略图并选择「导入为草稿」。
