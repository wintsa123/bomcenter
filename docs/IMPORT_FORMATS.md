# 导入格式与字段映射

导入入口：`POST /api/import/preview`（上传/切换预览）+ `POST /api/import/commit`（提交）。
前端「导入 BOM / 工程」向导按“上传 → 预览与确认 → 完成”三步调用这两个接口；所有解析都在本机完成，不访问外网（配置的 `kicad-cli` 也只在本地执行）。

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
| Fritzing | `.fz`、`.fzz` | 提取器件清单 |
| IPC-2581、KiCad 网表 | XML 或 KiCad S 表达式网表 | 提取器件清单 |
| PADS、Protel 网表 | `.net`、`.tel`、`.ascnet` | 提取器件清单 |
| KiCad `.kicad_pcb` | 扩展名或文本内容以 `(kicad_pcb` 开头 | 原生解析封装/焊盘/属性，并提取 Edge.Cuts 板框生成 PCB 3D 模型（详见 3.4） |
| KiCad `.kicad_sch` | 扩展名或文本内容以 `(kicad_sch` 开头 | 原生解析 symbol 的 Reference/Value/Footprint/MPN 等属性（无 3D） |
| KiCad 工程 `.zip` | ZIP 内同时有 `.kicad_pcb`/`.kicad_sch` | 优先原理图 BOM，叠加 PCB 3D 模型（无原理图时用 PCB BOM） |
| Eagle `.sch` / `.brd` | XML（含 `<eagle`，可能带 `<!DOCTYPE>`） | 原生解析（`roxmltree`）；`.brd` 同时提取 layer 20 板框与封装焊盘生成 3D |
| Eagle 工程 `.zip` | ZIP 内 `.sch`/`.brd` | 优先 `.sch` BOM，叠加 `.brd` 3D |
| Altium `.SchDoc` | OLE/CFB 复合文档（含 `/FileHeader` 流） | 原生解析（`cfb`）：组件/位号/参数/封装实现（无 3D） |
| Altium `.PcbDoc` | OLE/CFB 复合文档（含 `/Components6/Data` 流） | 原生解析器件流得到 BOM（无坐标 → 无 3D）；流缺失时尝试 `kicad-cli` 转换 |
| Altium 工程 `.zip` | ZIP 内 `.SchDoc`/`.PcbDoc` | 优先 `.SchDoc` BOM，`.PcbDoc` 只作 3D 备用 |
| OrCAD `.dsn`、PADS `.sch`/`.pcb`/`.asc`、DipTrace `.dch`/`.dip`、CADSTAR `.csa`/`.cpa`、LTspice `.ltspice`/`.asc`、EasyEDA、P-CAD、Easy-PC、TARGET 3001!、SolidWorks、FabMaster 等 | 扩展名 + 可选 `BOM_KICAD_CLI` | 经外部 `kicad-cli`（KiCad 11+ 的 `sch import` / `pcb import`）转为 KiCad 后按 3.4 解析；未配置时返回 `KICAD_CLI_NOT_CONFIGURED`（`.brd` 非 Eagle XML、`.sch` 非 Eagle XML 也只有走该桥） |
| `.kicad_pro` / `.prjpcb` / `.kicad_prl` / `.kicad_mod` / `.bak` | 扩展名 | 返回 `400 INVALID_FILE` 并提示应上传的文件类型 |
| KiCad 5 旧版 `.sch` | 文本首行 `EESchema Schematic File` | `400 UNSUPPORTED_KICAD_LEGACY`，提示另存 `.kicad_sch` 或导出 BOM |

> 空文件、损坏文件、无法识别的格式返回 `400 INVALID_FILE`。上传上限由 `BOM_MAX_UPLOAD_MB` 控制（默认 32MB）。
> 外部转换器：环境变量 `BOM_KICAD_CLI` 指定 `kicad-cli` 路径（`off`/`false` 禁用），未设置时依次尝试 `/opt/kicad/bin/kicad-cli`、`/usr/bin/kicad-cli`、`/usr/local/bin/kicad-cli` 与 PATH。转换在系统临时目录执行，超时 120 秒；转换失败返回 `400 CONVERT_FAILED`（消息含 kicad-cli 输出）。
> 打包 ZIP 一律支持：按条目判断是 KiCad / Eagle / Altium / 嘉立创 / xlsx 工作簿，再分派到对应解析器。

## 2. 表格类（CSV / Excel）

### 2.1 表头与工作表

- **工作表选择**：遍历全部工作表，按表头别名命中数与 BOM 行占比评分，默认选得分最高者；也可在预览中通过 `sheet` 切换。
- **表头行探测**：扫描前 10 个非空行，选别名命中最多的一行（至少命中 1 个；没有命中则取首个非空行）。可通过 `header_row` 指定（0 基）。
- **忽略列**：表头为 `序号`、`No`、`No.`、`编号`、`Index` 的列默认不映射、也不作为属性导入。

### 2.2 字段映射（`mapping`）

每个目标字段对应一个 0 基列索引，未映射为 `null`：

| 字段 | 含义 | 内置别名（不区分大小写、忽略空白） |
| --- | --- | --- |
| `designator` | 位号 | 位号、Designator、RefDes、Reference、位号(RefDes)、位号(Designators)、Designators、Reference Designator、Reference Designators、Ref、Refs、Part Reference、Part Reference Designator、Design Item ID |
| `qty` | 数量/用量 | 数量、用量、Qty、Quantity、单片用量、数量(PCS)、Qty Per Board、Quantity Per Board、Quantity Required、QTY、数量(个) |
| `value` | 数值或型号 | 数值或型号、数值、Value、Comment、参数、型号值、Value/Type、Value Comment、Component Value |
| `package` | 封装 | 封装、Footprint、Package、封装规格、PCB Footprint、Footprint Name、Package Name、Case、封装/规格 |
| `mpn` | 厂家型号 | 厂家型号、制造商型号、MPN、Manufacturer Part、Manufacturer Part Number、型号、Mfr Part、Mfr Part Number、Manufacturer Part No、Part Number、PartNumber、Device Name |
| `manufacturer` | 品牌/厂家 | 厂家、品牌、Manufacturer、Brand、制造商、Mfr、Manufacturer Name、Company |
| `supplier` | 供应商 | 供应商、Supplier、Supplier Name、Vendor、供货商 |
| `supplier_part` | 立创料号/供应商料号 | 立创料号、立创编码、供应商料号、Supplier Part、LCSC Part、LCSC、商品编号、Supplier Part Number、Supplier Part Number 1、Supplier Part #、Supplier Part 1、Supplier 1、LCSC Part #、LCSC Part Number、LCSC Part No、JLCPCB Part #、JLC Part、JLC Part #、立创商城料号、立创商城编号 |
| `assembly` | 装配状态 | 装配、Assembly、贴片状态、Assembly Variant、Layer、Side |
| `confirm_status` | 确认状态 | 确认状态、状态、Status、Confirm、Confirmed |
| `note` | 备注 | 备注、Remark、Notes、Note、Remarks、Comment (Note) |
| `description` | 描述 | 描述、Description、规格描述、Part Description、Comment Description |
| `datasheet_url` | 数据手册链接 | 数据手册、Datasheet、数据手册链接、Datasheet URL、Datasheet Link、Datasheet Link 1、Datasheet 1 |
| `category` | 分类 | 分类、类别、Category、Component Type、Part Type、Type |

- 预览返回建议 `mapping`（按别名匹配；`value` 优先于 `comment` 等）。用户可改任意映射，也可在 JSON 预览时传 `mapping` 覆盖。
- `attribute_columns`：额外作为属性保存的列索引数组（用表头名作为属性名）。缺省 = 所有未被 `mapping` 使用且不是忽略列的列。

### 2.3 行归一化

- 跳过全空行；跳过 `designator` / `value` / `mpn` / `supplier_part` 全部为空的行。
- 字段全部 trim；`supplier_part` 去空白转大写；`designators` 按 2.4 规范化。
- `qty`：解析整数（去空白，允许 `pcs`/`个`/`PCS` 后缀、`3.0` 视作 3）。若 qty 缺失/非法 → 取位号个数；若位号也为空 → 1。若 qty 列存在但与位号个数不一致 → `QTY_MISMATCH` 警告。0.3.0 起提交时数量统一由位号数决定（与预览一致）；无位号行保留解析到的数量。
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

### 3.4 KiCad / Eagle / Altium 原生解析（0.3.0）

**通用规则**（`import/eda.rs`）：
- 器件实例 → 候选 `PreviewRow`（位号/数值/封装/MPN/厂家/供应商料号/描述/数据手册/分类/属性），再按 `candidate_identity`（与嘉立创相同的身份键：`lcsp:<料号>` → `mpn:<mpn>|<封装>` → `val:<value>|<封装>|<厂家>` → 每行独立）合并位号、计算 `qty = 位号数` 与 `stats`。
- 跳过：电源符号（KiCad `power:` 库 / `#` 开头位号）、位号含 `?`、`in_bom no`、`dnp yes`、`attr board_only/exclude_from_bom`；跳过的数量以 `EDA_SKIPPED` 提示。
- 分类：位号前缀 → 文本关键词（`value` + `description`）→ 默认分类。
- 规格属性：从器件参数/属性中抽取（MPN、Manufacturer、LCSC Part/Supplier Part、Description、Datasheet 等进入核心字段；其余非内部键作为自定义属性，经 `extract_attributes` 从文本补内置属性）。
- 空结果 → `400 NO_VALID_ROWS`。

**KiCad**（`import/kicad.rs`，自写的 S-expr 解析器）：
- `.kicad_sch`：顶层 `symbol` 实例；读 `property`（Reference/Value/Footprint/Datasheet/Description/MPN/Manufacturer/LCSC Part/JLCPCB Part #/Supplier Part/Supplier 等）；`in_bom no`、`dnp yes`、`power:` 库、`#` 位号跳过。
- `.kicad_pcb`：`footprint` 的 `property Reference/Value`；封装名取 `property Footprint` 或 `footprint` 名；位号缺失/含 `?`/仅板图（attr board_only 等）跳过。
- **PCB 3D**（`board_model`）：板框取 `Edge.Cuts` 图层的 `gr_line`/`gr_arc`（三点圆弧采样）/`gr_rect`/`gr_circle`/`gr_poly` 及封装内 `fp_*` 图形；板厚取 `general.thickness`（默认 1.6）；元件中心为 footprint `at` 的 `x,y`，旋转取 `at` 的第三参数（源坐标传 `rotation`，`BoardBuilder` 统一翻转 y 并取反）；尺寸优先 `JLC_3D_Size`（`WxHxT` 或 `W x H x T`），否则焊盘包围盒（pad `at + size`，考虑旋转），再退回 `package_size(封装, 值, 描述)`；`side` 由 `layer` 是否 `B.Cu` 决定为 `bottom`。
- `.zip`：解析全部 `.kicad_sch` 合成 BOM；有 `.kicad_pcb` 时取其板框/元件作为 `board_model`。
- 每个封装读取首个模型引用的路径、偏移、旋转与缩放。ZIP 可附带引用的 `.step` 或 `.stp`，单文件最大 8 MB，合计最大 16 MB。重名文件不自动选用。WRL 引用尝试查找同名 STEP，不直接解析 WRL。

**Eagle**（`import/eagle.rs`，`roxmltree`；允许 `<!DOCTYPE eagle SYSTEM "eagle.dtd">`）：
- `.sch`：`<parts><part name library deviceset device value>`；封装名经 `libraries/library/devicesets/deviceset/devices/device@package` 查找（键 `lib|deviceset|device`）；`<attribute name value>`（MPN/Manufacturer/LCSC Part/Supplier Part/Description/Datasheet 等）。
- `.brd`：`<elements><element name library package value x y rot>`；`rot` 如 `R90`/`MR90`/`SMR180`（`M` = 镜像）；`layer=16` 或镜像 → `bottom`；封装焊盘包围盒取 `<packages><package>` 的 `pad`（`diameter`/`drill`）/`smd`（`dx,dy`）/`hole`（`drill`）。板框取 `<plain>` 中 `layer="20"` 的 `wire`/`circle`/`rectangle`/`polygon`（`vertex`）。单位：Eagle 9.x board 坐标是 mm（默认 `unit_scale=1`），若 layer 20 最大坐标 > 1000 则按 mil（0.0254）换算。坐标 y 取反、`rotation = -rot` 传给 `BoardBuilder`（源坐标 y 向下）。
- `.zip`：同 KiCad（优先 `.sch` BOM，`.brd` 叠加 3D）。

**Altium**（`import/altium.rs`，`cfb` 读取 OLE/CFB 复合文档）：
- `.SchDoc`：`/FileHeader`（+ `/Additional`）流为「4 字节小端长度（低 24 位为数据长度，高 8 位为 flag）+ 参数文本块」记录；文本块按 NUL 截断、windows-1252 解码、`|` 分隔 `KEY=VALUE`。`RECORD=1` 为器件，`RECORD=34`（Designator）的 `TEXT` 为位号，`RECORD=41`（Parameter）的 `NAME`/`TEXT` 为 Comment/Value/Footprint/Description/MPN/Manufacturer/LCSC 等，`RECORD=45`（Implementation，`MODELTYPE` 含 PCB 不含 3D）的 `MODELNAME` 为封装。记录索引从 0 起，按 `OWNERINDEX` 归属父器件。
- `.PcbDoc`：读 `/Components6/Data`（或 `/Components/Data`）参数块：`SOURCEDESIGNATOR`/`DESIGNATOR` 为位号、`PATTERN` 为封装、`COMMENT` 为数值、`DESCRIPTION`、`PARAMETERS`（`K=V|...`）。Altium 的 PCB 坐标在二进制段中，本模块不解析，因此**不产生 3D 模型**；缺少器件流时返回 `400 UNSUPPORTED_ALTIUM_PCBDOC`（若配置了 `kicad-cli` 则转交其 `pcb import --format altium`）。
- `.zip`：优先 `.SchDoc` 的 BOM，`.PcbDoc` 作为 3D 备用。

**kicad-cli 桥**（`import/kicad_cli.rs`）：对 `format_for_extension` 列出的扩展名（`dsn`、`brd`（非 Eagle）、`pcb`、`sch`（非 Eagle）、`asc`、`dch`、`dip`、`csa`、`cpa`、`ltspice`、`asc_sch`、`pcad`、`sol`、`fab`、`prj`、`pcb2`）以及扩展名未知但非表格/非 Eagle/KiCad/Altium 的文本，调用 `kicad-cli pcb import|sch import --format <hint> --output <tmp>`，再按 `.kicad_pcb`/`.kicad_sch` 解析；`format_hint_for` 给出格式值（如 `.pcb`/`.asc` → `pads`、`.dsn` → `orcad`、`.dch`/`.dip` → `diptrace`、`.cpa` → `cadstar` 等，未知 → `auto`）。`kicad-cli` 11 的 `pcb import` 支持 `auto,pads,altium,eagle,cadstar,fabmaster,pcad,solidworks,easypc,target3001`；`sch import` 支持 `auto,altium,eagle,cadstar,easyeda,easyedapro,ltspice,pads,diptrace,pcad,orcad,easypc,target3001`。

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
- 工程内同物料合并：位号并集（自然排序）、0.3.0 起数量 = 合并后的位号数、备注非空去重后以 `；` 拼接、装配/确认状态保留首个非空值（冲突 → `LINE_FIELD_CONFLICT`）。
- 0.3.0：导入匹配在精确去重键未命中时按回退顺序查找已有物料：`supplier_part` → `mpn + package` → `value + package + manufacturer` → `value + package`（仅已入库物料）；命中则复用（补齐空字段）。导入新建的物料 `in_library=0`（不进物料库，需在工程页「BOM 导入物料库」入库）；复用的已入库物料保持入库。
- 三种提交模式：`create` / `replace` / `merge`（见 API 文档）。`replace` 与 `merge` 不改目标工程名；`description` 仅在非空时更新。
- 导入工程后计入用量，装配时扣减。已扣减工程的覆盖和合并返回 `409 PROJECT_CONSUMED`，需先撤销扣减。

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
5. 嘉立创工程：工程详情页直接显示提取到的原理图页 / PCB 预览图，点击可全屏查看；导入向导第 2 步可看到缩略图。
6. 0.3.0 工程 / EDA 文件：导入向导第 2 步显示识别格式与「可查看 3D」标记；提交后工程详情页可「3D 预览」（含 PCB 数据时）并可「BOM 导入物料库」把未入库物料按套数入库。
