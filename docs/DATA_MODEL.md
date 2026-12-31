# 数据模型与领域规则

本文描述 `bomcenter` 的持久化结构、内置数据、去重/归类/位号规则、BOM 合并语义与读模型。所有内容以仓库代码为准：表结构见 [`crates/bomcenter/migrations/0001_init.sql`](../crates/bomcenter/migrations/0001_init.sql)，领域规则见 [`crates/bomcenter/src/domain/`](../crates/bomcenter/src/domain/)，读写逻辑见 [`crates/bomcenter/src/repo/`](../crates/bomcenter/src/repo/)。

## 1. 存储位置与运行时参数

| 项 | 值 |
| --- | --- |
| 数据目录 | `BOM_DATA_DIR`（本地默认 `data`，Docker 为 `/data`） |
| 主数据库 | `<BOM_DATA_DIR>/bomcenter.db`（SQLite 3） |
| WAL 文件 | `bomcenter.db-wal`、`bomcenter.db-shm`（运行时由 SQLite 维护） |
| 导入暂存 | `<BOM_DATA_DIR>/staging/<token>.json`（解析结果 JSON，按 `BOM_STAGING_TTL_SECS` 过期） |
| 迁移 | 编译期通过 `sqlx::migrate!("./migrations")` 内嵌进二进制，启动时自动执行；当前有 `0001_init.sql`、`0002_stock_projects.sql`、`0003_library_images_3d.sql` |

SQLite 连接参数（`crates/bomcenter/src/db.rs`）：

- `journal_mode = WAL`，`synchronous = NORMAL`，`foreign_keys = ON`，`busy_timeout = 10s`
- 连接池 `max_connections = 6`，获取连接超时 15s，数据库文件不存在时自动创建
- 迁移在连接池建立后立即执行

备份时必须同时包含 `bomcenter.db`、`bomcenter.db-wal`、`bomcenter.db-shm`，或者先停服务再拷（见 README 的备份小节）。

时间戳统一为 UTC 的 RFC 3339 毫秒格式（如 `2026-01-01T00:00:00.000Z`），由应用层 `util::now_iso()` 写入；表默认值用 SQLite 的 `strftime('%Y-%m-%dT%H:%M:%fZ','now')`。

## 2. 表结构与关系

```
categories 1 ──── N parts 1 ──── N part_attributes N ──── 1 attribute_defs
                       │
                       │ 1
                       │
                       N
projects 1 ──── N bom_items N ──── 1 parts（同一物料可在多个工程各有一行，同一工程同一物料最多一行）
                       │
                       1 ── N bom_items（project_id，级联删除）
```

### 2.1 `categories` — 分类

| 列 | 类型 | 约束 / 默认 | 说明 |
| --- | --- | --- | --- |
| `id` | INTEGER | PK AUTOINCREMENT | |
| `name` | TEXT | NOT NULL UNIQUE | 分类名（区分大小写唯一） |
| `sort_order` | INTEGER | NOT NULL DEFAULT 0 | 展示顺序（越小越靠前）；新建未指定时取当前最大值 + 10 |
| `created_at` | TEXT | NOT NULL DEFAULT now | |

内置 13 个分类见 §3。

### 2.2 `parts` — 物料

| 列 | 类型 | 约束 / 默认 | 说明 |
| --- | --- | --- | --- |
| `id` | INTEGER | PK AUTOINCREMENT | |
| `dedupe_key` | TEXT | NOT NULL UNIQUE | 去重键（规则见 §6） |
| `category_id` | INTEGER | NOT NULL REFERENCES `categories(id)` ON DELETE RESTRICT | |
| `value` | TEXT | NOT NULL DEFAULT '' | 数值或型号（如 `10uF`、`STM32F103C8T6`） |
| `package` | TEXT | NOT NULL DEFAULT '' | 封装（如 `0805`、`LQFP-48`） |
| `mpn` | TEXT | NOT NULL DEFAULT '' | 厂家型号（MPN） |
| `manufacturer` | TEXT | NOT NULL DEFAULT '' | 厂家 / 品牌 |
| `supplier` | TEXT | NOT NULL DEFAULT '' | 供应商 |
| `supplier_part` | TEXT | NOT NULL DEFAULT '' | 供应商料号（立创料号，保存前去空白并转大写） |
| `description` | TEXT | NOT NULL DEFAULT '' | 描述 |
| `datasheet_url` | TEXT | NOT NULL DEFAULT '' | 数据手册链接 |
| `stock_qty` | INTEGER | NOT NULL DEFAULT 0 CHECK (`stock_qty >= 0`) | **现有库存**（手头实物数量，0 ~ 1 000 000 000）。只能通过库存调整（`PUT /api/parts/{id}/stock`、`PATCH /api/parts/{id}` 的 `stock_qty`）、「BOM 导入物料库」或装配扣减/撤销改变；应用层拒绝设为负数（`400 INVALID_STOCK`）。0.2.0 新增 |
| `in_library` | INTEGER | NOT NULL DEFAULT 1 CHECK 由应用层维护 | 0.3.0 新增。是否在物料库中显示：1 = 已入库（默认，连同 0.2.x 之前的所有旧数据）；0 = 由工程导入 / 工程 BOM 的 `new_part` 新建、尚未通过「BOM 导入物料库」入库。物料库列表与统计/分面只统计 `in_library=1` 的物料；`add_parts_to_library` 将其置 1 并写入现有库存 |
| `created_at` / `updated_at` | TEXT | NOT NULL DEFAULT now | 应用层在每次修改时刷新 `updated_at` |

索引：`ix_parts_category(category_id)`、`ix_parts_manufacturer(manufacturer)`、`ix_parts_mpn(mpn)`、`ix_parts_in_library(in_library)`；另有 `dedupe_key` 唯一约束自带的索引。

### 2.3 `attribute_defs` — 属性定义

| 列 | 类型 | 约束 / 默认 | 说明 |
| --- | --- | --- | --- |
| `id` | INTEGER | PK AUTOINCREMENT | |
| `key` | TEXT | NOT NULL UNIQUE | 属性键（字母/数字/下划线，创建后不可改） |
| `label` | TEXT | NOT NULL | 显示名称 |
| `data_type` | TEXT | NOT NULL DEFAULT 'text' CHECK (`text`\|`number`) | 数据类型 |
| `unit` | TEXT | NOT NULL DEFAULT '' | 单位（如 `V`、`%`、`Ω`） |
| `sort_order` | INTEGER | NOT NULL DEFAULT 0（内置 10~80，自定义默认 500） | 展示顺序 |
| `filterable` | INTEGER | NOT NULL DEFAULT 1 | 是否可筛选（API 中为布尔） |

内置 8 个属性见 §4。

### 2.4 `part_attributes` — 物料属性值

| 列 | 类型 | 约束 | 说明 |
| --- | --- | --- | --- |
| `part_id` | INTEGER | NOT NULL REFERENCES `parts(id)` ON DELETE CASCADE | |
| `attribute_id` | INTEGER | NOT NULL REFERENCES `attribute_defs(id)` ON DELETE CASCADE | |
| `value_text` | TEXT | NOT NULL | 展示/比较用文本（如 `50V`、`±10%`、`X5R`） |
| `value_num` | REAL | NULL | 数值型属性的数值（基本单位），由领域规则计算，文本属性为 NULL |

主键 `(part_id, attribute_id)`；索引 `ix_part_attributes_text(attribute_id, value_text)`、`ix_part_attributes_num(attribute_id, value_num)`。

写入规则：

- 属性值 `value_text` 保存 trim 后的原文，`value_num` 由 `compute_value_num(value_text, data_type, unit)` 计算（见 §4.3）。
- 修改属性定义的 `data_type` 或 `unit` 时，服务会在同一事务中重算该属性全部 `part_attributes.value_num`。
- 删除属性定义会一并删除其全部属性值（`ON DELETE CASCADE`，实现里也显式删除）。
- API 中 `PATCH /api/parts/{id}`：`attributes` 里出现的 key，值非空 = 写入/覆盖，值为 `null` 或空串 = 删除该属性，未出现的 key 保持不变。

### 2.5 `projects` — 工程

| 列 | 类型 | 约束 / 默认 | 说明 |
| --- | --- | --- | --- |
| `id` | INTEGER | PK AUTOINCREMENT | |
| `name` | TEXT | NOT NULL UNIQUE COLLATE NOCASE | 工程名，大小写不敏感唯一；trim 后 1~100 字符 |
| `description` | TEXT | NOT NULL DEFAULT '' | 描述 |
| `source_type` | TEXT | NOT NULL DEFAULT 'manual' | 来源：手工新建为 `manual`；导入时记录检测到的来源/格式（如 `csv`、`xlsx`、`jlc_epro2` 等，见 [IMPORT_FORMATS.md](IMPORT_FORMATS.md)） |
| `source_file` | TEXT | NOT NULL DEFAULT '' | 导入时的原始文件名（手工新建为空） |
| `status` | TEXT | NOT NULL DEFAULT 'active' | 兼容字段，迁移 0004 统一为 active |
| `stock_consumed` | INTEGER | NOT NULL DEFAULT 0 CHECK (`stock_consumed` IN (0,1)) | 是否已装配扣减库存。为 1 时 BOM 锁定（禁止增删改行/换料/导入 replace/merge/改状态），且该工程不再占用库存。0.2.0 新增 |
| `consumed_at` | TEXT | NULL | 最近一次装配扣减时间（ISO 8601 UTC）；未扣减为 NULL。0.2.0 新增 |
| `board_model` | TEXT | NULL | 0.3.0 新增。PCB 3D 模型 JSON（`Board3dModel`，见 API 文档 `GET /api/projects/{id}/board3d`）；NULL 表示没有可用的 PCB 数据。导入提交时写入：`create`/`replace` 覆盖（本次无模型则清空），`merge` 仅本次有模型时更新 |
| `created_at` / `updated_at` | TEXT | NOT NULL DEFAULT now | 每次 BOM 行增删改、工程改名/改描述都会刷新 `updated_at` |

### 2.6 `bom_items` — 工程 BOM 行

| 列 | 类型 | 约束 / 默认 | 说明 |
| --- | --- | --- | --- |
| `id` | INTEGER | PK AUTOINCREMENT | |
| `project_id` | INTEGER | NOT NULL REFERENCES `projects(id)` ON DELETE CASCADE | |
| `part_id` | INTEGER | NOT NULL REFERENCES `parts(id)` ON DELETE RESTRICT | |
| `designators` | TEXT | NOT NULL DEFAULT '' | 规范化后的位号串（大写、展开区间、去重、自然排序、英文逗号连接），如 `C1,C2,C3` |
| `qty` | INTEGER | NOT NULL DEFAULT 1 CHECK (`qty >= 0`) | 数量；应用层另限制 0 ~ 1 000 000 |
| `note` | TEXT | NOT NULL DEFAULT '' | 备注 |
| `assembly` | TEXT | NOT NULL DEFAULT '' | 装配状态（自由文本，如 `装配`、`不装`、`DNP`、`Top`、`Bottom`） |
| `confirm_status` | TEXT | NOT NULL DEFAULT '' | 确认状态（自由文本，如 `已确认`、`待确认`） |
| `created_at` / `updated_at` | TEXT | NOT NULL DEFAULT now | |

索引：`ix_bom_items_project(project_id)`、`ix_bom_items_part(part_id)`。

不变量与合并语义：

- **同一工程内同一 `part_id` 最多一行**（由写路径 `add_or_merge_item` 保证，数据库没有唯一约束；并发写入时仍按事务串行处理）。不同工程可以对同一物料各有一行。
- 0.3.0：**`qty` 由位号个数决定**。手工新增/修改（`add_item`/`patch_item`）：`qty = count_designators(designators)`（位号为空时为 1）；请求里显式传的 `qty` 被忽略，只有在该行位号为空时手填 `qty` 才生效。合并（同工程同物料）后 `qty` 取合并后的位号数（若两边位号都为空才做 `qty` 相加）。导入时预览行的 `qty` 同样由位号数决定（见 IMPORT_FORMATS）。
- 删除物料时若仍被 BOM 行引用：默认 409 `PART_IN_USE`；`DELETE /api/parts/{id}?force=true` 会先删除其全部 BOM 行再删物料。

### 2.7 `stock_movements` — 库存流水（0.2.0 新增）

| 列 | 类型 | 约束 | 说明 |
| --- | --- | --- | --- |
| `id` | INTEGER | PK AUTOINCREMENT | |
| `batch_id` | TEXT | NOT NULL | 同一批扣减/撤销共享的批次 id（UUID） |
| `part_id` | INTEGER | NOT NULL REFERENCES `parts(id)` ON DELETE CASCADE | |
| `project_id` | INTEGER | NULL REFERENCES `projects(id)` ON DELETE SET NULL | `consume`/`unconsume` 指向工程；`set`/`adjust` 为 NULL |
| `delta` | INTEGER | NOT NULL | 库存变化量：正数入库/恢复，负数出库/扣减 |
| `kind` | TEXT | NOT NULL CHECK (`kind` IN ('set','adjust','consume','unconsume')) | `set` 设为绝对值、`adjust` 增减、`consume` 装配扣减、`unconsume` 撤销扣减 |
| `note` | TEXT | NOT NULL DEFAULT '' | 备注 |
| `created_at` | TEXT | NOT NULL | ISO 8601 UTC |

索引：`ix_stock_movements_part(part_id, id DESC)`、`ix_stock_movements_batch(batch_id)`、`ix_stock_movements_project(project_id, id DESC)`。

不变量：流水只增不改不删；`parts.stock_qty` 的变化与流水一一对应（每次扣减/撤销一个物料一条流水）；`unconsume` 按该工程最近一个 `consume` 批次反向恢复。

### 2.8 `settings` — 设置（0.2.0 新增）

| 列 | 类型 | 约束 | 说明 |
| --- | --- | --- | --- |
| `key` | TEXT | PK | 设置键：`site_name`、`mcp_enabled`、`mcp_token` |
| `value` | TEXT | NOT NULL | 值（`site_name` 文本 1~60 字符；`mcp_enabled` 为 `"0"`/`"1"`；`mcp_token` 为 `bom_mcp_` + 32 位小写十六进制，未生成时为空串） |
| `updated_at` | TEXT | NOT NULL | ISO 8601 UTC |

默认值：`site_name` = `BOM 配件库`，`mcp_enabled` = `0`，`mcp_token` = `""`（**不会自动生成**；需在设置页或 `POST /api/settings/mcp-token/rotate` 主动生成）。`mcp_token` 轮换后旧令牌立即失效。

### 2.9 `project_assets` — 工程图片资产（0.2.0 新增）

| 列 | 类型 | 约束 | 说明 |
| --- | --- | --- | --- |
| `id` | INTEGER | PK AUTOINCREMENT | |
| `project_id` | INTEGER | NOT NULL REFERENCES `projects(id)` ON DELETE CASCADE | |
| `kind` | TEXT | NOT NULL | `schematic`（原理图页）\| `pcb`（PCB 预览）\| `panel` \| `other` |
| `name` | TEXT | NOT NULL | 显示名（嘉立创文档标题，如 `P1`、`PCB1`） |
| `doc_uuid` | TEXT | NOT NULL DEFAULT '' | 嘉立创文档 UUID（`IMAGE/<uuid>.<ext>` 的文件名主体）；合并导入时按它覆盖同名资产 |
| `mime` | TEXT | NOT NULL | `image/webp` \| `image/png` \| `image/jpeg` |
| `width` / `height` | INTEGER | NULL | 图片像素尺寸（解析失败为 NULL） |
| `byte_size` | INTEGER | NOT NULL | 图片字节数 |
| `data` | BLOB | NOT NULL | 图片原始字节（单张 ≤ 2MB、合计 ≤ 12MB、最多 30 张，超限跳过） |
| `created_at` | TEXT | NOT NULL | ISO 8601 UTC |

索引：`ix_project_assets_project(project_id, id)`。列表接口（`GET /api/projects/{id}`）只返回元数据（`ProjectAssetMeta`），不读 `data`；图片字节由 `GET /api/projects/{id}/assets/{asset_id}` 单独返回。删除工程级联删除其资产。

### 2.10 `part_images` — 物料图片缓存（0.3.0 新增）

| 列 | 类型 | 约束 | 说明 |
| --- | --- | --- | --- |
| `part_id` | INTEGER | PK REFERENCES `parts(id)` ON DELETE CASCADE | 一个物料至多一张图片 |
| `status` | TEXT | NOT NULL CHECK (`status` IN ('ok','none','error')) | `ok` 有图片；`none` 查无图片（负缓存 7 天）；`error` 抓取失败（10 分钟后重试） |
| `mime` | TEXT | NOT NULL DEFAULT '' | `image/png` / `image/jpeg` / `image/webp` / `image/gif` |
| `width` / `height` | INTEGER | NULL | 图片像素尺寸（解析失败为 NULL） |
| `source_url` | TEXT | NOT NULL DEFAULT '' | 图片来源 URL（抓取时记录） |
| `source` | TEXT | NOT NULL DEFAULT '' | `jlc`（LCSC/JLCPCB 搜索接口抓取）\| `upload`（用户上传，永久保留） |
| `data` | BLOB | NOT NULL | 图片原始字节（≤ 3MB） |
| `checked_at` | TEXT | NOT NULL | 最近一次检查/抓取时间（判断 TTL 用） |
| `updated_at` | TEXT | NOT NULL | 最近一次写入时间 |

抓取策略（`repo::images`）：关键词顺序为 `supplier_part`（如 `C25804`，按料号精确匹配）→ `value`（如 `10uF`）→ `value + package` → `mpn`；查询 JLCPCB 元件搜索接口并下载图片。TTL：`ok` 30 天、`none` 7 天、`error` 10 分钟，用户上传的 `upload` 永不自动刷新。环境变量 `BOM_IMAGE_FETCH`（默认开启，`0`/`false`/`off`/`no` 关闭）控制是否允许外网抓取。`DELETE /api/parts/{id}/image` 删除缓存行。

### 2.11 `_sqlx_migrations`

SQLx 迁移记录表（`version`、`description`、`installed_on`、`success` 等），由 SQLx 自动维护，不需要手工操作。

## 3. 内置分类与自动归类

### 3.1 内置分类（13 个，按 `sort_order` 排序）

| sort_order | 名称 |
| --- | --- |
| 10 | 电阻 |
| 20 | 电容 |
| 30 | 电感/变压器 |
| 40 | 二极管/LED |
| 50 | 晶体管/MOS |
| 60 | 集成电路/模块 |
| 70 | 连接器 |
| 80 | 开关/按键 |
| 90 | 晶振/振荡器 |
| 100 | 传感器 |
| 110 | 射频/天线 |
| 120 | 保护器件 |
| 130 | 机电/其他（默认分类 `DEFAULT_CATEGORY`） |

分类可以改名、增删、调整顺序（`PATCH/DELETE /api/categories/{id}` 等）。仍被物料引用的分类不能删除（409 `CATEGORY_IN_USE`）。

> 自动归类规则输出的是**内置分类名称**。如果把内置分类改名或删除，新物料自动归类时会按名称查找失败，从而回落到 `机电/其他`（同样被改名/删除时物料创建会失败并记录内部错误日志）。建议保留内置分类名称不变；确实要改名时，导入/新建物料请显式指定分类。

### 3.2 自动归类优先级

`domain::category::infer_category(explicit, tags, designator, text)` 的判定顺序：

1. **显式分类**（表格导入的「分类」列、嘉立创工程的分类信息）：先按与内置分类名**完全相等**匹配；否则按关键词匹配。都匹配不到时继续后续步骤。
2. **标签**（嘉立创 DEVICE 的 `tags`）：**从后往前**逐个标签做「完全相等或关键词」匹配（嘉立创标签通常由大类到具体类，越靠后越具体）。
3. **位号前缀**（见 §3.4）。
4. **文本关键词**：在 `value + " " + description`（或工程场景下等价文本）中匹配关键词（见 §3.3）。
5. 都失败 → `机电/其他`。

表格导入使用的顺序为：显式分类列 → 位号 → `value + description` 文本 → 默认分类（不传 tags）。嘉立创导入使用：显式分类/标签 → 位号 → 文本 → 默认分类。

### 3.3 关键词归类表

按以下顺序判断（**越具体的规则越先判断**），文本先转小写再做子串匹配（`contains`）：

| 顺序 | 目标分类 | 命中关键词（任一） |
| --- | --- | --- |
| 1 | 保护器件 | `保护`、`tvs`、`esd`、`浪涌`、`保险丝`、`压敏`、`气体放电` |
| 2 | 晶体管/MOS | `三极管`、`mos`、`晶体管`、`场效应`、`igbt` |
| 3 | 二极管/LED | `二极管`、`led`、`发光` |
| 4 | 电容 | `电容` |
| 5 | 电阻 | `电阻` |
| 6 | 电感/变压器 | `电感`、`变压器`、`磁珠`、`线圈` |
| 7 | 连接器 | `连接器`、`端子`、`插座`、`排针`、`排母` |
| 8 | 开关/按键 | `开关`、`按键` |
| 9 | 晶振/振荡器 | `晶振`、`振荡`、`晶体` |
| 10 | 传感器 | `传感器` |
| 11 | 射频/天线 | `射频`、`天线` |
| 12 | 集成电路/模块 | `芯片`、`集成电路`、`模块`、`mcu`、`单片机`、`电源管理`、`稳压`、`逻辑`、`通信`、`物联网`、`dcdc`、`ldo`、`存储器` |
| 13 | 机电/其他 | `机电`、`结构`、`电池`、`测试点`、`蜂鸣` |

### 3.4 位号前缀归类表

先匹配多字母前缀（完整前缀，不区分大小写），再匹配首字母：

| 多字母前缀 | 分类 |
| --- | --- |
| `LED` | 二极管/LED |
| `TVS`、`ESD`、`FUSE`、`FU` | 保护器件 |
| `FPC`、`USB`、`CON`、`CN`、`XS`、`XP` | 连接器 |
| `SW`、`KEY`、`BTN` | 开关/按键 |
| `ANT` | 射频/天线 |
| `XTAL`、`OSC` | 晶振/振荡器 |
| `MOS` | 晶体管/MOS |
| `IC` | 集成电路/模块 |
| `FB` | 电感/变压器 |
| `TP` | 机电/其他 |
| `BAT`、`BT`、`BZ` | 机电/其他 |
| `RF` | 连接器 |
| `RN`、`RA`、`RP` | 电阻 |
| `VD`、`ZD`、`DZ` | 二极管/LED |

首字母（未命中多字母前缀时）：

| 首字母 | 分类 | 首字母 | 分类 |
| --- | --- | --- | --- |
| `R` | 电阻 | `C` | 电容 |
| `L`、`T` | 电感/变压器 | `D` | 二极管/LED |
| `Q` | 晶体管/MOS | `U` | 集成电路/模块 |
| `J`、`P`、`X` | 连接器 | `S`、`K` | 开关/按键 |
| `Y` | 晶振/振荡器 | `F` | 保护器件 |
| `M`、`B`、`H` | 机电/其他 | 其它 | （继续尝试文本关键词） |

> 位号传入前已经规范化（大写、展开区间、按自然序排列），因此归类只看第一个位号的前缀。

### 3.5 手工新建物料时的归类

`POST /api/parts`、`POST /api/projects/{id}/items`（`new_part`）等不带 `category_id` 时：把 `value + " " + description` 交给关键词规则推断；推断出的内置分类名查库得到 `category_id`，若该名称不存在则回落到 `机电/其他` 分类；如果 `机电/其他` 也不存在，返回 500 内部错误。**不带分类时不会按位号归类**（新建物料 API 没有位号上下文）。

## 4. 属性体系

### 4.1 内置属性

| key | label | data_type | unit | sort_order | filterable |
| --- | --- | --- | --- | --- | --- |
| `voltage_rating` | 耐压 | number | V | 10 | true |
| `tolerance` | 容差 | number | % | 20 | true |
| `tempco` | 温度系数 | text | （空） | 30 | true |
| `power` | 功率 | number | W | 40 | true |
| `operating_temp` | 工作温度 | text | （空） | 50 | true |
| `rated_voltage_max` | 最大额定电压 | number | V | 60 | true |
| `rated_current` | 额定电流 | number | A | 70 | true |
| `impedance` | 阻抗 | number | Ω | 80 | true |

### 4.2 属性 key 规范化与别名

`domain::attr::attr_spec(label)` 把任意输入的属性名映射为属性定义规格（规范化 = trim、小写、只保留字母数字）：

| 规范化后的输入 | key |
| --- | --- |
| `voltagerating`、`ratedvoltage`、`额定电压`、`耐压`、`工作电压`、`额定工作电压` | `voltage_rating` |
| `tolerance`、`精度`、`容差`、`误差` | `tolerance` |
| `temperaturecoefficient`、`tempco`、`温度系数`、`温漂`、`温度系数温漂` | `tempco` |
| `powerwatts`、`power`、`功率`、`额定功率` | `power` |
| `operatingtemperature`、`operatingtemperaturerange`、`operatingtemp`、`工作温度`、`工作温度范围` | `operating_temp` |
| `ratedvoltagemax`、`最大额定电压`、`额定电压max` | `rated_voltage_max` |
| `ratedcurrent`、`额定电流` | `rated_current` |
| `impedance`、`阻抗` | `impedance` |

未命中别名的属性名：

- 取 trim 后的原文作为 `label`；
- `key` 由 `slugify(label)` 生成：ASCII 字母数字转小写，其它连续字符折叠成一个 `_`，去掉首尾 `_`；若结果为空、不含 ASCII 字母或以数字开头，则生成 `a_<8位fnv1a哈希>`（非 ASCII 名称如纯中文都会走哈希）；长度超过 64 时截断为前 52 字符 + `_` + 哈希；
- `sort_order` 为 500；`data_type` 按样本值推断（见 §4.3 的类型推断）。

`POST /api/attributes` 允许显式传 `key`（必须只含字母、数字、下划线，非空）；不传时用上述规则。创建后 `key` 不可修改。

### 4.3 数值解析与 `value_num`

`domain::value` 的解析规则（用于 `value_num` 计算和 attr 筛选）：

- 工程数值格式：`[±+-\s]? <数字> [倍率前缀] <单位>`，单位支持 `V`、`A`、`Ω`/`ohm`、`F`、`H`、`W`、`Hz`、`%`；前缀支持 `p`(1e-12)、`n`(1e-9)、`u`/`µ`/`μ`(1e-6)、`m`(1e-3)、`k`/`K`(1e3)、`M`(1e6)、`G`(1e9)。
- 例：`50V` → 50；`100nF` → 1e-7；`5.1kΩ` → 5100；`125mW` → 0.125；`±1%` → 1；`2.4GHz` → 2.4e9。`%` 不允许带倍率前缀。
- `±`、`+`、`-` 只作为前缀被忽略，**不表示负数**；`-40℃~+85℃`、`X5R`、`±100ppm/℃` 这类文本不会解析为数值。
- `parse_for_unit(text, unit_hint)`（`compute_value_num` 使用）：
  - 文本能按工程数值解析且单位与属性 `unit`（规范化到基本单位）相同或属性单位为空 → 使用解析值；
  - 纯数字（允许前导 `±`/`+`/`-`）→ 直接作为数值（单位由属性定义给出）；
  - 其余情况（单位不匹配或无法解析）→ `value_num = NULL`，但 `value_text` 仍保存原文。
- `data_type = 'text'` 的属性 `value_num` 恒为 `NULL`。
- 类型推断（`suggest_data_type`，导入自动注册属性时使用）：内置属性用固定类型；未知属性若样本值可识别出带单位数值 → `number` + 推断单位；若是纯数字 → `number` 无单位；否则 `text`。

### 4.4 从文本中抽取属性

仅作为**补充**：已有属性（属性列显式给出或属性列里同名）不会被文本抽取覆盖。

1. **描述键值对** `extract_from_description`：针对嘉立创风格的 `Description`，如 `容值:10uF;精度:±10%;额定电压:50V;温度系数:X5R;`：
   - 按 `;` / `；` 分段，每段按 `:` 或 `：` 分成键值对；
   - 键名经 `attr_spec` 映射，只接受内置 8 个属性；
   - 值为空、`-`、`—`、`--`、`N/A` 时忽略；同一 key 只取第一次出现。
2. **自由文本正则抽取** `extract_from_text`（对 `value` 和 `description` 各跑一次，结果去重）：
   - 耐压：`<数字>(kV|mV|V)`；
   - 容差：`±<数字>%` 或 `<数字>%`；
   - 功率：`<数字>(kW|mW|W)`；
   - 温度系数：介质代码 `X5R`、`X7R`、`X7S`、`X6S`、`Y5V`、`NP0`、`C0G`、`NPO`（统一转大写）；
   - 都要求前后字符不是字母/数字/`.`/`_`（边界检查），避免从型号 `0805W8F5101T5E` 之类文本里误判功率；
   - 同一 key 只取第一次匹配。

表格导入的属性构建顺序（`import/table.rs::build_row_attributes`）：属性列（按列索引顺序，同名属性 key 以先出现者为准，标签用 `attr_spec(label).label`）→ 对 `value` 做自由文本抽取 → 对 `description` 做自由文本抽取 → 从 `description` 抽取键值对。属性列缺省为「未被列映射使用、不是忽略列（序号/No./No/编号/Index）、表头非空」的所有列。

## 5. 位号规则（Designator）

`domain::designator`：

- **拆分**：按 `,`、`，`、`;`、`；`、`、`、`|`、任意空白及全角空格拆成 token，trim 后转大写。
- **区间展开**：token 形如 `前缀+起始数字 + 连接符 + [可选前缀]+结束数字`，连接符支持 `-`、`~`、`–`、`—`：
  - 如 `C1-C3` → `C1,C2,C3`；`R01~R03` → `R01,R02,R03`；`C1-3`（省略前缀）→ `C1,C2,C3`；
  - 起始前缀与结束前缀不同（如 `C1-R3`）、起始数字大于结束数字（`C3-C1`）、或区间长度超过 500 → **不展开**，token 原样保留；
  - 起始数字带前导零（如 `R01`）时按同样宽度补零。
- **规范化**：展开 → 去重 → 自然排序（数字段按数值比较，`C2 < C10`）→ 以英文逗号连接。`normalize_designators(" c1, C2  c3 ")` → `C1,C2,C3`。
- **计数**：`count_designators` 即规范化后位号个数。

## 6. 物料身份：去重键（dedupe_key）

`domain::dedupe::dedupe_key(value, package, mpn, manufacturer, supplier_part, category_id)` 按以下优先级取第一个可用项：

| 优先级 | 条件 | 去重键格式 | 说明 |
| --- | --- | --- | --- |
| 1 | `supplier_part` 非空 | `lcsc:<立创料号>` | 料号去空白并转大写，如 `lcsc:C22367830` |
| 2 | `mpn` 非空 | `mpn:<mpn>\|<封装>` | 两者都做「空白折叠 + 小写」 |
| 3 | `value` 非空 | `val:<value>\|<封装>\|<厂商>\|<分类 id>` | 同上规范化；分类 id 参与键 |
| 4 | 都为空 | `tmp:<uuid v4>` | 每次生成都不同，不参与重复合并 |

“空白折叠” = trim 后把连续空白折叠为一个空格再转小写。去重键在数据库上是 UNIQUE 约束。

**查找或创建（`POST /api/parts`、BOM 行 `new_part`、导入提交共用 `find_or_create_part`）：**

1. 规范化输入；若 `value`、`mpn`、`supplier_part` 三者都为空 → 400 `EMPTY_PART`。
2. 分类：显式 `category_id` 必须存在（404 `CATEGORY_NOT_FOUND`）；否则按 §3.5 从 `value + description` 推断。
3. 解析 `attributes` 中的 key，未知 key → 400 `UNKNOWN_ATTRIBUTE`（在写库前失败）。
4. 计算去重键；命中已有物料 → **复用**（返回 `reused: true`）：
   - 只补齐该物料为空的字段（`value/package/mpn/manufacturer/supplier/supplier_part/description/datasheet_url`），已有非空字段不覆盖；
   - 分类不变；
   - 只添加该物料尚不存在的属性 key，已有属性不覆盖、即使输入为空也不删除；
   - 有实际变更时刷新 `updated_at`。
5. 未命中 → 插入新物料及其属性（返回 `reused: false`）；若并发插入撞上唯一键，重试一次查找并复用。

**`PATCH /api/parts/{id}`：**

- 字段 `Some` 覆盖（trim；`supplier_part` 规范化），`None` 保持不变；`value`、`mpn`、`supplier_part` 不能全部为空（400 `EMPTY_PART`）。
- 重新计算去重键；若与其他物料冲突 → 409 `PART_DUPLICATE`（`details.existing_id`）。
- `attributes`：出现的 key，非空值写入/覆盖（重算 `value_num`），`null`/空串删除，未出现保持不变；未知 key → 400 `UNKNOWN_ATTRIBUTE`（写库前失败）。
- 响应 `{"part": Part, "reused": false}`。

## 7. BOM 行合并语义

### 7.1 手工新增 / 修改 / 删除

`POST /api/projects/{id}/items`（`repo::items::add_item`）：

- `part_id` 与 `new_part` 必须二选一：都缺 → 400 `PART_REQUIRED`，都有 → 400 `PART_CONFLICT`。`new_part` 走 `find_or_create_part`（可能复用已有物料）。`part_id` 不存在 → 404 `PART_NOT_FOUND`。
- `designators` 规范化（§5）；0.3.0：**`qty` = 位号个数**（无位号则为 1），请求中的 `qty` 被忽略；`note`/`assembly`/`confirm_status` trim，缺省为空串。
- 若该工程已有相同 `part_id` 的行 → **合并**：
  - `designators`：两串分别解析后合并、去重、自然排序（`C1,C2` + `C2,C3` → `C1,C2,C3`）；
  - `qty`：**= 合并后的位号数**（两边位号都为空时才 `qty` 相加）；
  - `note`：两边按 `；` / `;` 拆段、trim、去空、去重保序，以中文分号 `；` 拼接；
  - `assembly`、`confirm_status`：保留已有非空值；已有为空则取新值；
  - 否则插入新行。
- `new_part` 新建的物料 `in_library=0`（未入物料库）；已存在的物料保持不变。
- 无论新增还是合并，都会刷新工程的 `updated_at`；响应是最终的 `BomItem`（含完整 `part`）。

`PATCH /api/projects/{id}/items/{item_id}`（`repo::items::patch_item`）：

- 工程或行不存在（或行不属于该工程）→ 404 `PROJECT_NOT_FOUND` / `ITEM_NOT_FOUND`。
- 传入的字段覆盖（文本 trim）；`None` 不变、空串清空文本字段。0.3.0：传入非空 `designators` 时 `qty` 重算为位号数；仅当该行位号为空且显式传 `qty` 时手填值生效（须在 0~1 000 000，否则 400 `INVALID_QTY`）。
- 换料：`part_id` / `new_part` 二选一（同时传 → 400 `PART_CONFLICT`），`merge` 缺省为 `true`：
  - `merge = true` 且同一工程里**另有一行**（排除当前行）属于目标物料 → 把当前行（含本次字段修改后的 designators/qty/note）合并进那一行（规则同上），删除当前行，返回合并后的另一行；
  - 否则（无另一行，或 `merge = false`）→ 仅把当前行的 `part_id` 改成目标物料（不与别的行合并）。
- 任何修改都会刷新当前行与工程的 `updated_at`；响应是最终的 `BomItem`。

`DELETE /api/projects/{id}/items/{item_id}`：删除该行并刷新工程 `updated_at`，返回 204；行不存在/不属于该工程 → 404 `ITEM_NOT_FOUND`。

### 7.2 工程详情与导出的行顺序

`GET /api/projects/{id}`（`repo::projects::load_project_detail`）与 CSV 导出使用同一顺序：

1. 分类的 `sort_order` 升序；
2. 分类名升序；
3. 每行第一个位号的自然顺序（`designators` 逗号前的第一个）；
4. 整串位号的自然顺序；
5. 行 `id` 升序兜底。

`GET /api/projects` 按 `updated_at DESC, id DESC`。

### 7.3 导入的三种模式

`POST /api/import/commit` 的 `mode`：

| 模式 | 语义 |
| --- | --- |
| `create` | 新建工程（名称唯一性按 NOCASE 检查；重名 → 409 `PROJECT_NAME_EXISTS`，`details.existing_project_id` 给出已有工程 id）。若解析结果中同一物料出现多行，先按物料分组再写入。 |
| `replace` | 指定已有工程（`target_project_id` 必须存在）：删除该工程原有全部 BOM 行后写入新行；工程名称/描述按请求更新（若改名撞名 → 409 `PROJECT_NAME_EXISTS`），`source_type`/`source_file` 更新为本次导入。 |
| `merge` | 指定已有工程：保留原有行，对解析出的每个物料——若该工程已有该物料行则合并（位号合并、数量相加、备注合并、`assembly`/`confirm_status` 保留已有非空值），否则新增行；不删除未出现在本次导入中的原有行。 |

导入过程中物料统一走 `find_or_create_part`（去重键复用、只补空字段/缺失属性），响应中的计数含义：`parts_created`（新建物料数）、`parts_reused`（复用物料数）、`parts_updated`（复用时被补齐了字段或属性的物料数）、`lines_created`、`lines_merged`、`lines_removed`（replace 模式删除的旧行数）。导入成功后删除该 token 的暂存文件。

> 精确的分组与计数细节见 [`crates/bomcenter/src/import/commit.rs`](../crates/bomcenter/src/import/commit.rs) 与 [IMPORT_FORMATS.md](IMPORT_FORMATS.md)。

## 8. 删除与约束汇总

| 操作 | 结果 |
| --- | --- |
| 删除分类 | 分类下仍有物料 → 409 `CATEGORY_IN_USE`（`details.part_count`）；否则删除，204 |
| 删除属性定义 | 级联删除所有物料的该属性值，204 |
| 删除物料 | 被 BOM 行引用且 `force` 不为真 → 409 `PART_IN_USE`（`details.projects: [{project_id, project_name, qty}]`，按工程聚合）；`force=true` 时删除其全部 BOM 行（并刷新这些工程的 `updated_at`）后再删物料及其属性值，204 |
| 删除工程 | 删除其全部 BOM 行后删除工程；物料保留；**已扣减库存的工程不会自动返还库存**（需先撤销扣减），204 |
| 工程改名 / 新建 | 名称大小写不敏感唯一；重名 → 409 `PROJECT_NAME_EXISTS`（`details.existing_project_id`）；空名 → 400 `PROJECT_NAME_REQUIRED`；超过 100 字符 → 400 `PROJECT_NAME_TOO_LONG` |
| 分类名 | trim 后不能为空（400 `CATEGORY_NAME_REQUIRED`）；重名 → 409 `CATEGORY_NAME_EXISTS`（`details.existing_id`） |
| 属性 key | 只允许字母数字下划线（400 `INVALID_ATTRIBUTE_KEY`）；重名 → 409 `ATTRIBUTE_KEY_EXISTS`（`details.key`）；`data_type` 只允许 `text`/`number`（400 `INVALID_DATA_TYPE`）；属性名不能为空（400 `ATTRIBUTE_LABEL_REQUIRED`） |
| 修改已扣减工程 | 改 BOM 行（增/改/删/换料）、导入 `replace`/`merge`、改 `status` → 409 `PROJECT_CONSUMED`（先 `POST /api/projects/{id}/unconsume`） |
| 装配扣减 | 已扣减 → 409 `PROJECT_CONSUMED`；空 BOM → 400 `EMPTY_BOM`；库存不足且 `allow_negative=false` → 409 `INSUFFICIENT_STOCK`（`details.shortages`），事务回滚不部分扣减 |
| 撤销扣减 | 未扣减 → 409 `PROJECT_NOT_CONSUMED`；找不到扣减批次 → 409 `CONSUME_BATCH_NOT_FOUND` |
| 库存调整 | `qty` 越界 → 400 `INVALID_STOCK`；`delta` 导致负数 → 400 `INVALID_STOCK`（`details: {stock_qty, delta}`）；`qty`/`delta` 同时给或都不给、`delta=0` → 400 `INVALID_STOCK_UPDATE` |
| 工程图片资产 | 单张 > 2MB、合计 > 12MB、超过 30 张：导入时**跳过**该图（不报错）；预览 token/key 非法 → 400 `INVALID_TOKEN` / `INVALID_ASSET_KEY`；资产不存在 → 404 `ASSET_NOT_FOUND` |

## 9. 读模型

### 9.1 `Part`

`repo::parts::load_parts` 装配：

- `category_name`：分类表当前名称；
- `attributes`：该物料的全部属性值，按 `(attribute_defs.sort_order, attribute_id)` 排序；每项含 `attribute_id`、`key`、`label`、`unit`、`data_type`、`value_text`、`value_num`；
- `usage`：每个使用该物料的工程一行，按 `project_id` 升序；`qty` = 该工程中该物料所有 BOM 行数量之和（正常情况下至多一行），`designators` = 这些行位号合并去重自然排序后的字符串，`project_name` 为工程当前名称，`project_status` 为工程状态（固定为 `active`），`consumed` 表示该工程是否已扣减库存。
- `stock_qty`：`parts.stock_qty`；
- `reserved_qty`：已占用 = 所有 `status='active'` 且 `stock_consumed=0` 的工程中该物料 BOM 用量合计（`SUM(bom_items.qty)`，批量一次聚合查询，无 N+1）；
- `available_qty` = `stock_qty - reserved_qty`（可为负，表示超占/缺料）。

### 9.2 `ProjectSummary`

| 字段 | 含义 |
| --- | --- |
| `line_count` | 该工程 BOM 行数（`COUNT(bom_items.id)`） |
| `part_count` | 不同物料数（`COUNT(DISTINCT part_id)`） |
| `total_qty` | 数量合计（`COALESCE(SUM(qty), 0)`） |
| `category_count` | 这些物料涉及的不同分类数（`COUNT(DISTINCT parts.category_id)`） |
| `source_type` / `source_file` | 见 §2.5 |
| `status` / `stock_consumed` / `consumed_at` | 见 §2.5 |
| `asset_count` | 该工程 `project_assets` 行数（`COUNT`） |
| `shortage_count` | 未扣减工程中全局可用量为负的 BOM 行数，已扣减时为 0 |
| `pending_part_count` | 0.3.0：本工程 BOM 中 `in_library=0` 的不同物料数（页面「BOM 导入物料库」按钮显示的数量） |
| `has_board_model` | 0.3.0：`projects.board_model` 是否非空（能否查看 PCB 3D） |

`BomItem` 读模型（0.3.0）：`is_shortage`（本行是否缺料，与上面 `shortage_count` 同口径逐行计算）与 `shortage_qty`（缺料数量：`active` 行 = `max(0, -available_qty)`，已扣减/不缺料为 0）。

### 9.3 `Stats` 与 `Facets`

`GET /api/facets`（`repo::facets::build_facets`）每次基于全库实时聚合，不受 `/api/parts` 筛选条件影响：

- 0.3.0：`stats` 中与物料相关的统计（`parts`、`used_parts`、`unused_parts`、`total_stock`、`low_stock_parts`）、分类 `part_count`、`manufacturers`/`packages` 及属性 `values`/`min`/`max` 都只统计 **`in_library=1`** 的物料；`projects`、`bom_items` 仍为全量。
- `stats.parts` = 已入库物料数；`projects` = 工程总数；`bom_items` = BOM 行总数；`used_parts` = 出现在任意 BOM 行中的已入库不同物料数；`unused_parts = parts - used_parts`。
- `stats.total_stock` = `SUM(parts.stock_qty)`（已入库物料）；`low_stock_parts` = 可用量 ≤ 0 的已入库物料数。
- `categories`：全部分类（含 `part_count`，只计已入库物料），按 `sort_order, id`。
- `manufacturers` / `packages`：已入库物料的非空值按出现次数降序、取值升序取前 **200** 个（`{value, count}`）。
- `projects`：全部工程的 `{id, name}`，按名称 NOCASE 升序、id 升序。
- `attributes`：全部属性定义（按 `sort_order, id`）；`filterable = true` 时 `values`（只计已入库物料）按出现次数降序、`value_text` 升序取前 200 个取值（`{value, value_num, count}`，区分 `value_text`/`value_num` 组合），`filterable = false` 时 `values` 为空数组；`data_type = 'number'` 时给出 `min`/`max`（已入库物料 `value_num` 的非空最小/最大值），文本属性为 `null`。

### 9.4 导入预览（`PreviewResponse`）的读法

- `kind`：`table`（表格类）或 `jlc_project`（工程 / EDA 文件：嘉立创工程包、KiCad、Eagle、Altium 及 kicad-cli 转换结果）。
- `has_board_model`（0.3.0）：是否解析出 PCB 3D 模型（导入提交后 `/api/projects/{id}/board3d` 可用）。
- 表格类：`sheets`（全部工作表名）、`sheet`（当前工作表）、`header_row`（0 基的工作表物理行号）、`headers`、`mapping`、`attribute_columns`、`preview_rows`（前 20 条归一化数据行）、`warnings`、`stats`；`items` 为 `null`。
- 嘉立创工程类：`items` 为完整的分组后 BOM 行（不截断，前端可展示前 200 条）；`preview_rows` 为首次出现的若干行；`headers`/`mapping`/`sheets`/`sheet`/`header_row`/`attribute_columns` 为空或 `null`。
- `stats`：`row_count`（归一化后的行数/分组前条数）、`groups`（按候选身份去重后的物料组数）、`designator_count`（去重后的位号总数）、`total_qty`（数量合计）。
- 候选身份（`candidate_identity`）：`supplier_part` 非空 → `lcsc:<料号>`；否则 `mpn` 非空 → `mpn:<mpn>|<封装>`；否则 `value` 非空 → `val:<value>|<封装>|<厂商>`；否则 `solo:<行号>`（每行独立）。
- `assets`（0.2.0）：嘉立创工程包内提取的图片元数据列表（`PreviewAsset {key, kind, name, doc_uuid, mime, width, height, byte_size}`），CSV/Excel 为空数组；图片字节通过 `GET /api/import/preview-asset/{token}/{key}` 读取，暂存目录为 `staging/<token>.assets/`，提交成功后连同 JSON 一起删除。
- 0.3.0 新增 PCB 3D 模型解析：嘉立创 `.epru`（PCB 文档 OUTLINE 层 POLY + FOOTPRINT 焊盘）、KiCad `.kicad_pcb`（Edge.Cuts 板框 + 封装焊盘 / `JLC_3D_Size`）、Eagle `.brd`（layer 20 板框 + 封装 pad/smd/hole），详见 [IMPORT_FORMATS.md](IMPORT_FORMATS.md)。

## 9.5 库存口径与装配扣减（0.2.0）

- **现有库存** `parts.stock_qty`：手头实物数量。只能通过库存调整或装配扣减/撤销变化。
- **已占用** `reserved_qty` = Σ（`status='active'` 且 `stock_consumed=0` 的工程中该物料的 `bom_items.qty`）。
- **可用量** `available_qty` = `stock_qty - reserved_qty`，可为负。
- **装配扣减**（`POST /api/projects/{id}/consume`）：仅 `active` 且未扣减工程；按物料聚合本工程 BOM 用量，事务内逐物料 `stock_qty -= 需求` 并写 `consume` 流水（同 `batch_id`），成功后 `stock_consumed=1, consumed_at=now`。`allow_negative=false` 时任一物料库存不足则整单回滚并返回 409 `INSUFFICIENT_STOCK`；`allow_negative=true` 可扣成负数。扣减后该工程不再占用库存（因为已从现有库存扣除），且 BOM 锁定。
- **撤销扣减**（`POST /api/projects/{id}/unconsume`）：取该工程最近一个 `consume` 批次，按批次流水反向恢复 `stock_qty` 并写 `unconsume` 流水，`stock_consumed=0, consumed_at=NULL`，BOM 解锁。
- **缺料判定**：见 §9.2 的 `shortage_count` 与 MCP `check_bom`（[MCP.md](MCP.md)）。

## 10. 数据目录与备份要点

- 只有 `/data`（`BOM_DATA_DIR`）下的内容是持久数据；`/app` 是只读的二进制与前端资源，镜像升级会整体替换。
- 导入暂存（`staging/*.json`）是可丢弃的中间数据，TTL 过期后自动清理（清理发生在每次上传解析与预览请求时），备份时包含它不影响恢复。
- SQLite WAL 模式下，正在运行的数据库由 `bomcenter.db` + `-wal` + `-shm` 三者构成一致状态。**备份请先停容器**，或一次性同时复制三个文件；恢复时整目录还原。具体命令见 README 的「数据卷与持久化」一节。
