# HTTP API 参考

所有接口由后端直接提供，默认地址 `http://<host>:18086`（容器内 `8080`），路径前缀 `/api`。
请求与响应均为 JSON（导入预览上传为 `multipart/form-data`），UTF-8 编码。
前端与后端同源，无需 CORS。

## 管理员登录

除 `GET /api/health`、初始化状态和登录接口外，业务 API 均需携带登录 Cookie。MCP 继续使用独立令牌。

| 方法 | 路径 | 用法 |
| --- | --- | --- |
| GET | `/api/auth/setup` | 返回布尔值，`true` 表示尚未创建管理员 |
| POST | `/api/auth/login` | 提交 `username` 和 `password`。首次提交会注册唯一管理员，后续提交仅验证登录。成功返回 204 并设置有效期 7 天的 HttpOnly Cookie |
| GET | `/api/auth/session` | 已登录返回 204，未登录返回 401 |
| POST | `/api/auth/password` | 提交 `password` 和 `new_password`。新密码至少 8 个字符，最多 256 字节。成功后所有会话失效 |
| POST | `/api/auth/logout` | 退出当前会话，返回 204 |

## 错误格式

非 2xx 响应统一为：

```json
{
  "error": {
    "code": "PART_IN_USE",
    "message": "该物料被 2 个工程引用，无法删除",
    "details": { "projects": [ { "project_id": 1, "project_name": "工程A", "qty": 3 } ] }
  }
}
```

| HTTP | 含义 |
| --- | --- |
| 400 | 请求参数/文件格式错误（`INVALID_*`、`EMPTY_PART`、`UNKNOWN_ATTRIBUTE`、`INVALID_STOCK` 等） |
| 401 | MCP 令牌缺失/无效（`MCP_UNAUTHORIZED`） |
| 403 | MCP 服务已关闭（`MCP_DISABLED`） |
| 404 | 资源不存在（`*_NOT_FOUND`、`ASSET_NOT_FOUND`） |
| 409 | 业务冲突（重名、重复物料、被引用、已扣减工程被修改、库存不足等） |
| 413 | 上传文件超过 `BOM_MAX_UPLOAD_MB`（`FILE_TOO_LARGE`） |
| 415 | 不支持的上传格式（`UNSUPPORTED_EPRJ2`、`UNSUPPORTED_MEDIA_TYPE`） |
| 500 | `INTERNAL_ERROR`，详细信息只记录在服务日志 |

常见业务错误码：`CATEGORY_NAME_EXISTS`、`CATEGORY_IN_USE`、`ATTRIBUTE_KEY_EXISTS`、`PART_DUPLICATE`、`PART_IN_USE`、`PART_CONFLICT`、`PART_REQUIRED`、`PROJECT_NAME_EXISTS`、`PROJECT_NAME_REQUIRED`、`PROJECT_NAME_TOO_LONG`、`PROJECT_NOT_FOUND`、`ITEM_NOT_FOUND`、`INVALID_QTY`、`INVALID_ID`、`INVALID_QUERY`、`INVALID_REQUEST`。

0.2.0 新增业务错误码：`INVALID_STOCK`、`INVALID_STOCK_UPDATE`、`INSUFFICIENT_STOCK`（`details.shortages`）、`PROJECT_CONSUMED`、`PROJECT_DRAFT`、`PROJECT_NOT_CONSUMED`、`EMPTY_BOM`、`INVALID_PROJECT_STATUS`、`SITE_NAME_REQUIRED`、`SITE_NAME_TOO_LONG`、`MCP_DISABLED`、`MCP_UNAUTHORIZED`、`ASSET_NOT_FOUND`、`INVALID_ASSET_KEY`、`NO_VALID_ROWS`。

0.3.0 新增业务错误码：`IMAGE_NOT_FOUND`（物料无图片）、`INVALID_IMAGE`（图片类型/大小不合法）、`PART_NOT_IN_PROJECT`（添加到物料库时物料不在该工程 BOM）、`BOARD3D_NOT_FOUND`（工程没有 PCB 3D 数据）、`UNSUPPORTED_ALTIUM_PCBDOC`、`KICAD_CLI_NOT_CONFIGURED`、`CONVERT_FAILED`。

## 1. 健康检查

### `GET /api/health`

```json
{ "status": "ok", "version": "0.3.0", "time": "2026-12-30T04:31:33.700Z" }
```

---

## 2. 分类

### `GET /api/categories` → `Category[]`

```json
[{ "id": 1, "name": "电阻", "sort_order": 10, "part_count": 9 }]
```

按 `sort_order, id` 排序。`part_count` 为引用该分类的物料数。

### `POST /api/categories` → `201 Category`

请求：`{ "name": "自定义分类", "sort_order": 200 }`（`sort_order` 可省略，默认 `max + 10`）。
`name` trim 后非空且唯一；重名返回 `409 CATEGORY_NAME_EXISTS`；空名 `400 CATEGORY_NAME_REQUIRED`。

### `PATCH /api/categories/{id}` → `Category`

请求：`{ "name": "新名称", "sort_order": 15 }`，两个字段均可选。

### `DELETE /api/categories/{id}` → `204`

分类下仍有物料时返回 `409 CATEGORY_IN_USE`，`details.part_count` 为物料数（需先把物料改到别的分类）。

---

## 3. 属性定义

### `GET /api/attributes` → `AttributeDef[]`

```json
{
  "id": 1, "key": "voltage_rating", "label": "耐压", "data_type": "number",
  "unit": "V", "sort_order": 10, "filterable": true, "part_count": 12
}
```

`key` 是稳定标识（`[a-zA-Z0-9_]+`），`label` 是显示名，`data_type` 为 `text` 或 `number`，`filterable` 控制 facet 是否给出取值。

### `POST /api/attributes` → `201 AttributeDef`

请求字段：`label`（必填）、`key?`、`data_type?`、`unit?`、`sort_order?`、`filterable?`。
- `key` 省略时：内置别名（如“耐压”→`voltage_rating`）优先，否则由 label 生成 slug，纯中文等无法生成时用 `a_<hash>`。
- `key` 冲突 → `409 ATTRIBUTE_KEY_EXISTS`；非法 key → `400 INVALID_ATTRIBUTE_KEY`；非法 data_type → `400 INVALID_DATA_TYPE`。
- 内置属性已包含：`voltage_rating`(耐压,V)、`tolerance`(容差,%)、`tempco`(温度系数,text)、`power`(功率,W)、`operating_temp`(工作温度,text)、`rated_voltage_max`(最大额定电压,V)、`rated_current`(额定电流,A)、`impedance`(阻抗,Ω)。

### `PATCH /api/attributes/{id}` → `AttributeDef`

请求：`{ "label"?, "data_type"?, "unit"?, "sort_order"?, "filterable"? }`；**key 不可修改**。
修改 `data_type` 或 `unit` 时会按新定义重算所有物料该属性的 `value_num`。

### `DELETE /api/attributes/{id}` → `204`

删除定义并级联删除所有物料上的该属性值。

---

## 4. 物料

### 数据结构 `Part`

```json
{
  "id": 5,
  "category_id": 2,
  "category_name": "电容",
  "value": "10uF",
  "package": "0805",
  "mpn": "HGC0805R5106K500NSLJ",
  "manufacturer": "Chinocera(华瓷)",
  "supplier": "LCSC",
  "supplier_part": "C22367830",
  "description": "10uF ±10% 50V",
  "datasheet_url": "https://...",
  "attributes": [
    {
      "attribute_id": 1, "key": "voltage_rating", "label": "耐压", "unit": "V",
      "data_type": "number", "value_text": "50V", "value_num": 50.0
    }
  ],
  "usage": [
    {
      "project_id": 1, "project_name": "BMS-GPS-V1.0", "qty": 3, "designators": "C1,C2,C3",
      "project_status": "active", "consumed": false
    }
  ],
  "stock_qty": 100,
  "reserved_qty": 3,
  "available_qty": 97,
  "in_library": true,
  "created_at": "2026-12-30T04:31:50.779Z",
  "updated_at": "2026-12-30T04:31:50.779Z"
}
```

- `attributes` 按属性定义 `sort_order, id` 排序；`value_text` 为原始文本，`value_num` 仅数值属性有值（已换算到基本单位：V、A、Ω、F、H、W、Hz、%）。
- `usage` 按工程聚合：`qty` 为该工程下该物料所有 BOM 行数量之和，`designators` 为位号并集（自然排序、英文逗号分隔）。
- `project_status` 固定为 `active`，按 `consumed` 判断是否已扣减。
- `stock_qty`：现有库存（手头实物数量，≥ 0）；`reserved_qty`：已占用 = 所有 `status='active'` 且未扣减工程的 BOM 用量合计；`available_qty` = `stock_qty - reserved_qty`（可为负）。口径详见 [DATA_MODEL.md](DATA_MODEL.md) 与 [MCP.md](MCP.md)。
- `supplier_part` 存储时去空白并转大写。
- `in_library`（0.3.0）：是否已加入物料库。由「导入工程」或工程 BOM 里 `new_part` 新建的物料初始为 `false`（仅存在于工程 BOM，不计入物料库列表与统计）；通过「BOM 导入物料库」`POST /api/projects/{id}/parts/add-to-library` 入库后变为 `true` 并写入现有库存；手动新建物料需有正库存才能显示。现有库存降至 0 或以下自动移出物料库，保留流水和工程引用。

### `GET /api/parts` → `PartListResponse`

```json
{ "items": [ /* Part */ ], "projects_by_part": { "12": [{ "id": 3, "name": "电源板" }] }, "total": 27, "page": 1, "page_size": 50 }
```

查询参数（可任意组合）：

| 参数 | 说明 |
| --- | --- |
| `q` | 在数值、MPN、厂家、封装、供应商料号和描述中匹配字面子串。空白分隔的关键词全部命中，忽略大小写，统一 μ/µ/u。最多 16 个不同关键词，合计 1024 字节 |
| `category_id` | 一个或多个分类 id，重复参数或逗号分隔；同键多值 OR |
| `manufacturer` | 品牌/厂家，重复参数或逗号分隔；同键多值 OR |
| `package` | 封装，重复参数或逗号分隔；同键多值 OR |
| `project_id` | 按工程标签筛选，包含直接引用以及数值和耐压均一致的物料 |
| `unused=true` | 只返回未被任何工程使用的物料 |
| `used=true` | 只返回被至少一个工程使用的物料（`unused` 优先） |
| `stock` | 库存状态：`in`（可用量 > 0）\| `low`（可用量 ≤ 0 且现有库存 > 0）\| `out`（兼容旧参数，零库存已移出库，返回空列表）\| `over`（可用量 < 0）\| `all`（不按库存筛选，且包含可用量 ≤ 0 的物料） |
| `include_unavailable=true` | 0.3.0：不隐藏可用量 ≤ 0 的物料（默认列表隐藏可用量 ≤ 0 的物料；`stock=low/out/over` 或 `stock=all` 时自动放开） |
| `in_stock=true` | 等价于 `stock=in`（可用量 > 0） |
| `attr` | 属性筛选，可重复，格式 `key:op:value`；条件之间为 AND |
| `sort` | `relevance`（有搜索词时默认，完整型号优先，再按 BM25 排序）\| `updated_at`（无搜索词时默认）\| `value` \| `category` \| `manufacturer` \| `supplier_part` \| `usage_count` \| `available` \| `stock` \| `reserved` |
| `order` | `asc` \| `desc`（默认 `desc`） |
| `page` | 从 1 开始，默认 1 |
| `page_size` | 默认 50，最大 200 |

`attr` 运算符（`key` 为属性定义的 `key`）：

| op | 说明 |
| --- | --- |
| `eq` / `ne` | 相等/不等；数值属性比较 `value_num` 并忽略单位文本，文本属性不区分 ASCII 大小写 |
| `contains` | 文本包含（不区分 ASCII 大小写） |
| `gte` / `lte` | 数值大于等于/小于等于；筛选值按属性单位解析（`16`、`16V` 均可）；无法解析为数值时按文本比较 |
| `in` | 值用逗号分隔，多值 OR（如 `X5R,X7R`） |
| `exists` | `true`/`false`，判断物料是否拥有该属性 |

示例：

```bash
curl -G 'http://127.0.0.1:18086/api/parts' \
  --data-urlencode 'attr=voltage_rating:gte:16' \
  --data-urlencode 'attr=tolerance:lte:5' \
  --data-urlencode 'manufacturer=YAGEO(国巨)' \
  --data-urlencode 'page_size=20'

curl -G 'http://127.0.0.1:18086/api/parts' \
  --data-urlencode 'attr=tempco:in:X5R,X7R' \
  --data-urlencode 'unused=true'

# 只看有可用库存的物料，按可用量从多到少
curl -G 'http://127.0.0.1:18086/api/parts' \
  --data-urlencode 'stock=in' \
  --data-urlencode 'sort=available' \
  --data-urlencode 'order=desc'
```

未知属性 key → `400 UNKNOWN_ATTRIBUTE`；格式错误 → `400 INVALID_ATTR_FILTER`；非法分类 id/sort/page/stock → `400 INVALID_QUERY`。

0.3.0 过滤约定：`GET /api/parts` 只返回 `in_library=true` 的物料（工程导入生成但尚未入库的物料不显示，任何筛选参数都不例外）；此外**不传 `stock` 时默认隐藏可用量 ≤ 0 的物料**（可用量 = 现有库存 − 已占用）。要包含可用量 ≤ 0 的物料请传 `stock=all` 或 `include_unavailable=true`。

### 物料图片

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET / POST | `/api/parts/{id}/match` | 读取或按需匹配，POST 重新查询。GET 可加 `?preview=true` 优先读取本地关联和上传状态。 |
| PUT | `/api/parts/{id}/match` | `{"code":"C8734"}` 关联资源，空字符串取消，保留原 BOM 料号 |
| GET / PUT / DELETE | `/api/parts/{id}/step` | 读取、上传或移除单颗 STEP，上传使用 multipart 字段 `file`，最大 8 MB |
| GET | `/api/models/kicad?path=Resistor_SMD.3dshapes/R_0603_1608Metric.step` | 读取 KiCad 标准库 STEP 或按需下载并缓存 |
| GET | `/api/parts/{id}/image` | 返回图片字节（`Content-Type: image/png\|jpeg\|webp\|gif`）；无图 → `404 IMAGE_NOT_FOUND`；物料不存在 → `404 PART_NOT_FOUND` |
| PUT | `/api/parts/{id}/image` | `multipart/form-data` 字段 `file`（≤ 2MB，PNG/JPEG/WebP/GIF）；成功返回 `Part`。物料不存在 → `404 PART_NOT_FOUND`；类型或大小不合法 → `400 INVALID_IMAGE` |
| DELETE | `/api/parts/{id}/image` | `204`，清除图片缓存（下次 GET 重新按 LCSC/JLCPCB 抓取） |

`POST /api/settings/image-cache/clear` 接收 `{"older_than_days":30}`，必填整数 0 至 36500，0 清除全部抓取成功的物料图片。返回 `{"removed":数量}`，不影响手动上传图片和工程图。

`POST /api/settings/model-cache/clear` 使用相同的请求和响应格式，按服务器文件修改时间清除下载的 OBJ 和 KiCad STEP。0 表示全部，手动 STEP、工程和图片不受影响。

导入工程的 BOM 仅通过文件导入更新，手动增删改明细或强制删除关联物料返回 409 `IMPORT_REQUIRED`。

图片缓存表为 `part_images`：按原始或关联料号查询 JLCPCB 元件搜索接口抓取并缓存（成功后长期保存、无图 7 天、失败 10 分钟后重试；用户上传的图片永久保留）。环境变量 `BOM_IMAGE_FETCH=0|false|off|no` 可关闭外网抓取（离线/测试环境）。

### `POST /api/parts` → `201 PartSaveResponse`

请求（`PartInput`，所有字段可选但至少要有 `value` / `mpn` / `supplier_part` 之一）：

```json
{
  "category_id": 2,
  "value": "10uF",
  "package": "0805",
  "mpn": "HGC0805R5106K500NSLJ",
  "manufacturer": "Chinocera(华瓷)",
  "supplier": "LCSC",
  "supplier_part": "C22367830",
  "description": "10uF ±10% 50V",
  "datasheet_url": "https://...",
  "stock_qty": 100,
  "attributes": { "voltage_rating": "50V", "tolerance": "±10%" }
}
```

- `category_id` 省略时根据 value/description 自动归类（默认「机电/其他」）；显式给出但不存在 → `404 CATEGORY_NOT_FOUND`。
- 按去重键查找（见 [DATA_MODEL.md](DATA_MODEL.md)）：已存在则**只补齐空字段、只添加缺失属性**，不覆盖已有值；返回 `reused: true`。新建返回 `reused: false`。
- `stock_qty`（可选，0..=1000000000，默认 0）：新建物料时的初始库存，会写一条 `set` 流水；复用时若物料现有库存为 0 且传入 `stock_qty > 0`，则补记入库流水。
- `attributes` 的 key 必须是已存在的属性定义，否则 `400 UNKNOWN_ATTRIBUTE`；值为 `null` 或 `""` 表示不写入/删除。
- 响应：`{ "part": Part, "reused": false }`。

### `GET /api/parts/{id}` → `Part`

不存在 → `404 PART_NOT_FOUND`。

### `PATCH /api/parts/{id}` → `PartSaveResponse`

请求为 `PartInput` 的任意子集；`null`/省略的字段保持不变，空字符串清空该文本字段（`value`/`mpn`/`supplier_part` 至少保留一个非空，否则 `400 EMPTY_PART`）。
`attributes` 语义：出现的 key 更新，值为 `null`/`""` 删除，未出现的 key 保持不变。
`stock_qty` 出现时直接设为该值（0..=1000000000），差值为 0 不写流水，否则写一条 `set` 流水；更推荐用 `PUT /api/parts/{id}/stock` 并带备注。
更新后重新计算去重键；与其它物料冲突 → `409 PART_DUPLICATE`，`details.existing_id` 为冲突物料 id。

### `POST /api/parts/remove` → `204`

提交本页选中的 1 至 200 项，例如 `[{"id":12,"stock_qty":5},{"id":15,"stock_qty":10}]`。服务端核对原库存，在同一事务中将库存清零并写入流水，保留工程、图片和物料信息。若库存变化则返回 `409 STOCK_CHANGED`，整批取消。

### `DELETE /api/parts/{id}?force=true` → `204`

- 未被任何 BOM 行引用：直接删除。
- 被引用且 `force` 不为 `true`：`409 PART_IN_USE`，`details.projects` 为按工程聚合的 `{project_id, project_name, qty}`。
- `force=true`：仅允许清理手动工程引用。若关联导入工程，返回 409 `IMPORT_REQUIRED`。允许时同一事务内删除引用它的 BOM 行，再删除物料（受影响工程更新 `updated_at`）。

---

## 5. 工程与 BOM 行

### 数据结构

`ProjectSummary`：

```json
{
  "id": 2, "name": "BMS-GPS-V1.0", "description": "", "source_type": "jlc_epro2",
  "source_file": "board.epro2", "status": "active", "stock_consumed": false, "consumed_at": null,
  "line_count": 26, "part_count": 26, "total_qty": 36, "category_count": 7,
  "asset_count": 2, "shortage_count": 0,
  "pending_part_count": 0, "has_board_model": false,
  "created_at": "...", "updated_at": "..."
}
```

`source_type` 取值：`manual`、`csv`、`xlsx`、`xls`、`xlsb`、`ods`、`jlc_epro2`、`jlc_epro`、`jlc_esch`、`jlc_eprj3`、`kicad_pcb`、`kicad_sch`、`kicad_zip`、`eagle_sch`、`eagle_brd`、`eagle_zip`、`altium_schdoc`、`altium_pcbdoc`、`altium_zip`，以及经 kicad-cli 转换的 `orcad_sch`、`allegro_brd`、`pads_pcb`、`pads_sch`、`pads_ascii`、`diptrace_sch`、`diptrace_pcb`、`cadstar_sch`、`cadstar_pcb`、`ltspice_sch`、`easyeda_sch`、`easyeda_pcb`、`pcad_pcb`、`easypc_pcb`、`target3001_pcb`、`solidworks_pcb`、`fabmaster_pcb`（由导入格式决定）。
`line_count`=BOM 行数，`part_count`=不同物料数，`total_qty`=数量合计（按行 qty 求和），`category_count`=不同分类数。

0.2.0 新增字段：

| 字段 | 说明 |
| --- | --- |
| `status` | 兼容字段，固定为 `active` |
| `stock_consumed` | 是否已装配扣减库存（`true` 时 BOM 锁定、不再占用库存） |
| `consumed_at` | 最近一次装配扣减时间（未扣减为 `null`） |
| `asset_count` | 工程图片资产数（原理图/PCB 预览图） |
| `shortage_count` | 未扣减工程中全局可用量为负的 BOM 行数，已扣减时为 0 |

0.3.0 新增字段：

| 字段 | 说明 |
| --- | --- |
| `pending_part_count` | 本工程 BOM 中尚未加入物料库（`in_library=false`）的不同物料数 |
| `has_board_model` | 是否存在可查看的 PCB 3D 模型（`/api/projects/{id}/board3d` 可用） |

`BomItem`：在 api 类型中包含 `id, project_id, part_id, designators, qty, note, assembly, confirm_status, created_at, updated_at`、`is_shortage`（0.3.0：本行是否缺料，与 `shortage_count` 同口径）、`shortage_qty`（0.3.0：缺料数量，不缺料为 0），以及完整 `part: Part`。

### 路由

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/api/projects` | 返回 **`ProjectSummary[]` 数组**（不是 `{items}`），按手动顺序返回，尚未排序的新工程按更新时间倒序置顶 |
| POST | `/api/projects/order` | 提交全部工程编号数组，例如 `[3,1,2]`。成功返回 204，编号重复、遗漏或不存在时返回 409 |
| POST | `/api/projects` | `{name, description?, status?}` → `201 ProjectSummary`；`source_type=manual`；`status` 缺省 `active`；名称 trim 非空、≤100、不区分大小写唯一，否则 `409 PROJECT_NAME_EXISTS`（`details.existing_project_id`） |
| GET | `/api/projects/{id}` | `{project: ProjectSummary, items: BomItem[], assets: ProjectAssetMeta[]}`，按分类顺序、位号自然排序；不存在 `404 PROJECT_NOT_FOUND` |
| PATCH | `/api/projects/{id}` | `{name?, description?}` → `ProjectSummary` |
| DELETE | `/api/projects/{id}` | `204`，级联删除 BOM 行，物料保留 |
| GET | `/api/projects/{id}/export.csv` | CSV 文件（见下） |
| POST | `/api/projects/{id}/items` | 仅手动工程可新增 BOM 行 → `200 BomItem` |
| PATCH | `/api/projects/{id}/items/{item_id}` | 仅手动工程可修改/换料 → `200 BomItem` |
| DELETE | `/api/projects/{id}/items/{item_id}` | 仅手动工程可删除，成功返回 `204` |
| POST | `/api/projects/{id}/consume` | 装配扣减库存 → `200 ConsumeResponse`（见第 8 节） |
| POST | `/api/projects/{id}/unconsume` | 撤销最近一次装配扣减 → `200 UnconsumeResponse` |
| GET | `/api/projects/{id}/assets/{asset_id}` | 工程图片字节（见第 10 节） |
| GET | `/api/projects/{id}/models/{code}` | 按工程内原始或已关联的立创料号读取缓存或下载 OBJ 文本。无模型或关闭下载且未命中时返回 204，非法料号返回 400，工程中无此料号返回 404。 |
| GET | `/api/projects/{id}/models` | 从服务器读取已转换的 STEP 封装网格，以封装名为键。未配置时返回 `{}`。 |
| GET | `/api/projects/{id}/board3d` | 0.3.0：PCB 3D 模型 JSON（`Board3dModel`，见下）；工程不存在 → `404 PROJECT_NOT_FOUND`；无模型 → `404 BOARD3D_NOT_FOUND` |
| POST | `/api/projects/{id}/parts/add-to-library` | 0.3.0：把本工程 BOM 中未入库的物料加入物料库并设置现有库存（见下） |

### PCB 3D 模型 `GET /api/projects/{id}/board3d`

可选字段包括图纸标识 `doc_uuid`、拼板位移数组 `offsets`（毫米）、与焊盘和走线逐项对应的 `pins`、`trace_nets`，与焊盘对应的可选引脚名 `pin_names`，以及图层 `layers` 和覆铜 `zones`。元件的 `code` 为立创料号。

响应 `Board3dModel`（单位 mm，原点在板框左下角，x 向右、y 向上）：

```json
{
  "unit": "mm",
  "board": {
    "outline": [[0, 0], [60, 0], [60, 40], [0, 40]],
    "thickness": 1.6, "width": 60.0, "height": 40.0
  },
  "components": [
    { "designator": "R1", "x": 10.0, "y": 8.5, "rotation": 90.0, "side": "top",
      "width": 2.5, "height": 1.3, "height_mm": 0.8, "package": "R0603" }
  ]
}
```

- `outline` 为板框闭合多边形顶点（不重复首点）；`thickness` 为板厚（无数据时 1.6）。
- `components`：`x`/`y` 为元件中心；`rotation` 为逆时针角度（度）；`side` 为 `top`/`bottom`；`width`/`height` 为板面内 X/Y 方向尺寸；`height_mm` 为元件高度。来源：KiCad（Edge.Cuts 板框 + 封装焊盘/`JLC_3D_Size`）、Eagle（layer 20 板框 + 封装焊盘）、嘉立创 `.epro2`（OUTLINE 层 POLY + 封装焊盘）。
- Altium `.PcbDoc` 原生解析只提供 BOM（不解析二进制坐标），不产生 3D 模型。
- 模型在导入提交时随工程保存（`projects.board_model`）：`create`/`replace` 覆盖（无 PCB 数据时清空），`merge` 仅在本次有 PCB 数据时更新。

### 添加到物料库 `POST /api/projects/{id}/parts/add-to-library`

请求：

```json
{ "items": [ { "part_id": 12, "qty": 100 }, { "part_id": 13, "qty": 20 } ] }
```

- 每个 `part_id` 必须在当前工程的 BOM 中，否则 `400 PART_NOT_IN_PROJECT`；`qty` 须在 `1..=1000000000`，否则 `400 INVALID_QTY`；工程不存在 → `404 PROJECT_NOT_FOUND`；物料不存在 → `404 PART_NOT_FOUND`。
- 同一 `part_id` 重复出现时只按第一条处理。
- `restock: true` 时累加已有库存并记录流水。省略时为兼容旧客户端跳过已入库物料。
- 响应：`{ "added": 2, "skipped": 0, "parts": [ Part, ... ] }`（`parts` 为请求中出现的物料最新数据）。
- 前端按「套数」批量填充 `qty = BOM 用量 × 套数`，由客户端算好后调用本接口。

### 新增 BOM 行

`POST /api/projects/{id}/items`：

```json
{
  "part_id": 5,
  "designators": "C1,C2",
  "qty": 2,
  "note": "",
  "assembly": "装配",
  "confirm_status": "已选型"
}
```

- `part_id` 与 `new_part` 必须二选一（同给或都不给 → `400 PART_REQUIRED` / `PART_CONFLICT`）。`new_part` 的格式同 `PartInput`，走与 `POST /api/parts` 相同的去重复用逻辑；由 `new_part` 新建的物料 `in_library=false`（需在工程页「BOM 导入物料库」入库）。
- 0.3.0：**数量由位号个数自动决定**（`qty` = 位号数，无位号时为 1）；请求中的 `qty` 字段被忽略（不再要求 `0..=1000000`，也不会触发 `INVALID_QTY`）。
- `designators` 会规范化（大写、展开区间、去重、自然排序）。
- 若该工程中已存在同一 `part_id` 的行：**合并**（位号并集、数量 = 合并后的位号数、备注用 `；` 拼接、装配/确认状态保留已有非空值），返回合并后的行。
- 已装配扣减库存的工程禁止任何 BOM 变更（新增/修改/删除行、换料）→ `409 PROJECT_CONSUMED`。

### 修改 BOM 行

`PATCH /api/projects/{id}/items/{item_id}`，字段均可选：

```json
{
  "designators": "C1,C2,C3",
  "qty": 3,
  "note": "备注",
  "assembly": "装配",
  "confirm_status": "已选型",
  "part_id": 6,
  "merge": true
}
```

- 只改传入字段；`designators` 自动规范化；0.3.0：传入非空 `designators` 时 **`qty` 重算为位号数**；仅当该行位号为空且请求显式传 `qty` 时手填值才生效（须在 `0..=1000000`，否则 `400 INVALID_QTY`）。
- 换料：`part_id` 或 `new_part`。`merge` 缺省 `true`：若同工程另有同物料行，则把当前行合并进那一行（当前行被删除，响应为合并后的行）；否则只改当前行的物料。`merge=false` 允许同物料出现多行。
- 行不存在或不属于该工程 → `404 ITEM_NOT_FOUND`。
- 已装配扣减库存的工程 → `409 PROJECT_CONSUMED`（需先 `POST /api/projects/{id}/unconsume`）。

### 导出 CSV

`GET /api/projects/{id}/export.csv`：

- UTF-8 BOM 开头、CRLF 行尾、标准 CSV 引号转义。
- 表头：`序号,分类,位号,数量,数值或型号,封装,厂家型号,厂家,供应商,立创料号,装配,确认状态,备注,描述,特殊属性`。
- `特殊属性` 为 `标签=值` 用 `; ` 连接（按属性 `sort_order`）。
- 响应头：`Content-Type: text/csv; charset=utf-8`，`Content-Disposition: attachment; filename="project-{id}.csv"; filename*=UTF-8''<编码后的工程名>.csv`。

---

## 6. 统计与筛选项

### `GET /api/facets` → `FacetsResponse`

```json
{
  "stats": {
    "parts": 27, "projects": 2, "bom_items": 53, "used_parts": 27, "unused_parts": 0,
    "total_stock": 1250, "low_stock_parts": 3
  },
  "categories": [ /* Category，含 part_count */ ],
  "manufacturers": [ { "value": "YAGEO(国巨)", "count": 1 } ],
  "packages": [ { "value": "0805", "count": 6 } ],
  "projects": [ { "id": 1, "name": "BMS-GPS-V1.0" } ],
  "attributes": [
    {
      "id": 1, "key": "voltage_rating", "label": "耐压", "unit": "V", "data_type": "number",
      "filterable": true, "sort_order": 10,
      "values": [ { "value": "50V", "value_num": 50.0, "count": 3 } ],
      "min": 2.5, "max": 150.0
    }
  ]
}
```

- `manufacturers` / `packages` 只含非空值，按 `count desc, value asc` 最多 200 条。
- `attributes.values` 按 `(value_text, value_num)` 分组、`count desc, value asc` 最多 200 条；非 `filterable` 属性返回空数组；数值属性给出 `min`/`max`。
- 0.2.0 新增统计：`total_stock`（全部物料现有库存合计）、`low_stock_parts`（可用量 ≤ 0 的物料数）。
- 0.3.0：以上统计（`parts`/`used_parts`/`unused_parts`/`total_stock`/`low_stock_parts`）、分类 `part_count`、`manufacturers`/`packages` 及属性取值/范围均只统计 **`in_library=true`** 的物料；`projects`/`bom_items` 仍统计全部工程与 BOM 行。

---

## 7. 导入

### `POST /api/import/preview`

同一路径支持两种 Content-Type：

**multipart/form-data（上传文件）**

| 字段 | 说明 |
| --- | --- |
| `file` | 必填，上传文件（单个） |
| `sheet` | 可选，工作表名（表格类文件；默认自动选择最匹配的工作表） |
| `header_row` | 可选，0 基表头行（默认自动探测） |

文件大小以 `BOM_MAX_UPLOAD_MB`（默认 32MB）为限，超过返回 `413 FILE_TOO_LARGE`。
服务端解析后把标准化数据保存到 `<BOM_DATA_DIR>/staging/<token>.json`，返回 `PreviewResponse`，其中 `token` 用于后续切换预览与提交。

**application/json（切换预览设置）**

```json
{
  "token": "0d6f...-...",
  "sheet": "Sheet2",
  "header_row": 1,
  "mapping": { "designator": 2, "qty": 1, "value": 3 },
  "attribute_columns": [11]
}
```

所有字段除 `token` 外可选；`mapping` 省略/为 null 表示按表头重新给出建议；`attribute_columns` 省略/为 null 表示使用默认（未映射且非忽略列）。返回同样的 `PreviewResponse`，不会重复上传。

**`PreviewResponse`**

```json
{
  "token": "uuid",
  "kind": "table",
  "detected_format": "csv",
  "original_name": "BOM.csv",
  "sheets": ["Sheet1"],
  "sheet": "Sheet1",
  "header_row": 0,
  "headers": ["序号", "数量", "位号", "数值或型号", "封装", "厂家型号", "厂家", "立创料号"],
  "mapping": {
    "designator": 2, "qty": 1, "value": 3, "package": 4, "mpn": 5,
    "manufacturer": 6, "supplier": null, "supplier_part": 7,
    "assembly": null, "confirm_status": null, "note": null,
    "description": null, "datasheet_url": null, "category": null
  },
  "attribute_columns": [],
  "preview_rows": [
    {
      "row": 1, "source_ref": null, "designators": "C1,C2,C3", "qty": 3,
      "value": "10uF", "package": "C0805", "mpn": "HGC0805R5106K500NSLJ",
      "manufacturer": "Chinocera(华瓷)", "supplier": "", "supplier_part": "C22367830",
      "assembly": "装配", "confirm_status": "已选型", "note": "",
      "description": "", "datasheet_url": "", "category": "电容",
      "attributes": { "耐压": "50V" }
    }
  ],
  "items": null,
  "warnings": [],
  "stats": { "row_count": 1, "groups": 1, "designator_count": 3, "total_qty": 3 },
  "suggested_project_name": "BOM",
  "assets": [],
  "has_board_model": false
}
```

- `kind`：`table`（CSV/Excel）或 `jlc_project`（工程 / EDA 文件：嘉立创工程包、KiCad、Eagle、Altium、kicad-cli 转换等；其 `items` 为分组后的 BOM 预览）。
- `detected_format`：`csv`、`xlsx`、`xls`、`xlsb`、`ods`、`jlc_epro2`、`jlc_epro`、`jlc_esch`、`jlc_eprj3`、`kicad_pcb`、`kicad_sch`、`kicad_zip`、`eagle_sch`、`eagle_brd`、`eagle_zip`、`altium_schdoc`、`altium_pcbdoc`、`altium_zip`，以及经 kicad-cli 转换的 `orcad_sch`、`pads_pcb`、`pads_sch`、`pads_ascii`、`diptrace_sch`、`diptrace_pcb`、`cadstar_sch`、`cadstar_pcb`、`ltspice_sch`、`easyeda_sch`、`easyeda_pcb`、`pcad_pcb`、`easypc_pcb`、`target3001_pcb`、`solidworks_pcb`、`fabmaster_pcb` 等。
- `has_board_model`（0.3.0）：是否解析出可查看的 PCB 3D 模型（导入提交后 `GET /api/projects/{id}/board3d` 可用）。
- 表格类：`sheets`、`sheet`、`header_row`、`headers`、`mapping`、`preview_rows`（最多 20 行）有值，`items` 为 null。
- 嘉立创工程类：`items` 为分组后的 BOM 预览（最多 200 行，结构同 `preview_rows`，`source_ref` 可记录来源说明），`sheets=[]`、`sheet=null`、`header_row=null`、`headers=[]`、`mapping=null`、`attribute_columns=[]`、`preview_rows=[]`。
- `stats`：`row_count` 有效数据行数（嘉立创为合并前器件数）、`groups` 分组数、`designator_count` 位号并集数、`total_qty` 数量合计。
- `warnings`：`{row?, level, code, message}`；`row` 为数据行号（从 1 开始，与 `preview_rows[].row` 一致）。
- `mapping` 的列索引为 0 基；`attribute_columns` 为额外作为属性导入的列索引。`mapping` 中未映射字段为 `null`。
- `assets`（0.2.0）：嘉立创工程包内 `IMAGE/<docUuid>.*` 提取出的图片元数据 `PreviewAsset {key, kind, name, doc_uuid, mime, width, height, byte_size}`；`kind` 为 `schematic` / `pcb` / `panel` / `other`，`name` 取文档标题（缺失时回退「原理图 <uuid 前 8 位>」等）；CSV/Excel 为空数组。图片字节用 `GET /api/import/preview-asset/{token}/{key}` 读取（见第 10 节）。
- 错误码：`INVALID_FILE`、`INVALID_SHEET`、`INVALID_HEADER_ROW`、`INVALID_MAPPING`、`INVALID_TOKEN`、`TOKEN_EXPIRED`、`TOO_MANY_ROWS`、`TOO_MANY_COLUMNS`、`TOO_MANY_SHEETS`、`TOO_MANY_LINES`、`UNSUPPORTED_EPRJ2`、`UNSUPPORTED_ALTIUM_PCBDOC`、`KICAD_CLI_NOT_CONFIGURED`、`CONVERT_FAILED`、`NO_VALID_ROWS`、`FILE_TOO_LARGE`、`UNSUPPORTED_MEDIA_TYPE`。

curl 示例：

```bash
curl -F 'file=@BOM-final-20261114.csv' http://127.0.0.1:18086/api/import/preview
curl -F 'file=@board.epro2' http://127.0.0.1:18086/api/import/preview
```

### `POST /api/import/library`

先向 `POST /api/import/library/rows` 提交预览参数（token 及表格映射等），取得完整 BOM 行。提交入库时在相同参数上增加 `quantities` 整数数组，顺序及长度与完整行列表一致，0 跳过。支持表格与工程文件，只累加库存并记录流水，不创建工程。旧表格客户端省略数量数组时只登记首次库存。返回 `{added, skipped, total_qty, warnings}`。

### `POST /api/import/commit`

请求（`ImportCommitRequest`）：

```json
{
  "token": "uuid",
  "sheet": "Sheet1",
  "header_row": 0,
  "mapping": { "designator": 2, "qty": 1, "value": 3, "package": 4, "mpn": 5, "manufacturer": 6, "supplier_part": 7 },
  "attribute_columns": [],
  "project": { "name": "BMS-GPS-V1.0", "description": "首次导入" },
  "mode": "create",
  "target_project_id": null
}
```

| 字段 | 说明 |
| --- | --- |
| `token` | 预览返回的 token；不存在/过期 → `400 TOKEN_EXPIRED`，格式非法 → `400 INVALID_TOKEN` |
| `sheet` / `header_row` / `mapping` / `attribute_columns` | 仅表格类使用；省略时使用暂存时的建议/默认值 |
| `project.name` | `create` 必填；`replace`/`merge` 时忽略（目标工程名不变） |
| `project.description` | `create` 直接写入；`replace`/`merge` 时非空才更新目标描述 |
| `mode` | `create` 新建工程；`replace` 清空目标工程原 BOM 行后写入；`merge` 按物料合并到目标工程 |
| `target_project_id` | `replace`/`merge` 必填；缺失 → `400 TARGET_PROJECT_REQUIRED`；不存在 → `404 PROJECT_NOT_FOUND` |

- 嘉立创工程类请求无需 `sheet`/`header_row`/`mapping`/`attribute_columns`（会被忽略）。
- 0.3.0：导入时新建的物料 `in_library=false`（不进物料库、不计入统计，需在工程页「BOM 导入物料库」）；命中已有物料（去重键精确匹配，或按立创料号 / MPN+封装 / 数值+封装+厂家 / 数值+封装 回退匹配）则复用（已入库的保持入库状态）。
- 0.3.0：解析出的 PCB 3D 模型随工程保存（`create`/`replace` 覆盖，`merge` 仅本次带模型时更新）。
- `create` 遇同名工程（不区分大小写）→ `409 PROJECT_NAME_EXISTS`，`details.existing_project_id`；失败不删除暂存，可用同一 token 改模式重试。
- 提交在单个 PostgreSQL 事务内完成；失败则回滚且保留暂存；成功后删除暂存文件。
- 若待导入行数为 0 → `400 NO_VALID_ROWS`。
- 单行数量非法 → `400 INVALID_QTY`。
- `replace`/`merge` 目标工程已装配扣减库存 → `409 PROJECT_CONSUMED`（需先撤销扣减）。
- 嘉立创工程包带图片时：`create`/`replace` 写入全部图片资产，`merge` 按 `doc_uuid` 覆盖同名资产、否则追加；`replace` 会先清空目标工程旧资产。

响应（`ImportCommitResponse`）：

```json
{
  "project_id": 1,
  "project_name": "BMS-GPS-V1.0",
  "mode": "create",
  "parts_created": 27,
  "parts_reused": 0,
  "parts_updated": 0,
  "lines_created": 27,
  "lines_merged": 0,
  "lines_removed": 0,
  "designator_count": 37,
  "total_qty": 37,
  "assets_saved": 2,
  "warnings": []
}
```

| 字段 | 含义 |
| --- | --- |
| `parts_created` | 新建物料数 |
| `parts_reused` | 命中已有物料的导入行数 |
| `parts_updated` | 复用并补齐了空字段/缺失属性的物料数（可能小于 `parts_reused`） |
| `lines_created` | 新增 BOM 行数 |
| `lines_merged` | 因同物料被合并掉的行数（导入内部合并 + 合并进已有 BOM 行） |
| `lines_removed` | `replace` 模式下清空的目标工程旧行数 |
| `designator_count` | 本次导入行位号并集个数 |
| `total_qty` | 本次导入行数量合计 |
| `assets_saved` | 本次写入的工程图片资产数（CSV/Excel 为 0） |
| `warnings` | 预览警告 + 提交阶段警告（如 `ATTR_CONFLICT`、`LINE_FIELD_CONFLICT`） |

### 预览警告码（常见）

| code | 说明 |
| --- | --- |
| `QTY_MISMATCH` | 数量列与位号个数不一致（以数量列为准） |
| `QTY_MISSING` / `QTY_INVALID` | 数量缺失/非法，已回退位号个数或 1 |
| `MISSING_DESIGNATOR` | 位号为空或嘉立创器件没有位号 |
| `MISSING_SUPPLIER_PART` | 缺少立创料号等提示 |
| `DNP_SKIPPED` | 嘉立创器件 `Add into BOM=no`，已跳过 |
| `PARSE_SKIPPED` | 记录流中无法解析的行被跳过（会在末尾汇总） |
| `ATTR_CONFLICT` | 复用物料时已有属性与导入值不同，保留物料库已有值 |
| `LINE_FIELD_CONFLICT` | 合并行时装配/确认状态等字段冲突，保留首个非空值 |
| `WARNINGS_TRUNCATED` | 同类警告超过上限被截断 |
| `EDA_SKIPPED` | 0.3.0：KiCad/Eagle/Altium 解析时跳过的无位号/含 `?`/DNP/仅板图器件 |
| `UNSUPPORTED_ALTIUM_PCBDOC` | 0.3.0：Altium `.PcbDoc` 无法直接解析（未配置 `BOM_KICAD_CLI` 时）；配置后自动转换 |

完整规则见 [IMPORT_FORMATS.md](IMPORT_FORMATS.md)。

---

## 8. 库存与装配扣减

库存口径（与 [MCP.md](MCP.md) 一致）：

- `stock_qty` 现有库存：手头实物数量，只能由库存调整、装配扣减/撤销改变；
- `reserved_qty` 已占用：所有 `status='active'` 且 `stock_consumed=0` 工程的 BOM 用量合计（同一物料多行相加）；
- `available_qty` 可用量 = `stock_qty - reserved_qty`，可为负（超占）；已扣减工程不再占用（已从现有库存扣除）。

### `PUT /api/parts/{id}/stock` → `Part`

调整某颗物料的现有库存，`qty` 与 `delta` 二选一：

```json
{ "qty": 100, "note": "仓库盘点" }
{ "delta": -5, "note": "领用" }
```

- `qty`：设为绝对值，`0..=1000000000`；写 `set` 流水（差值为 0 不写流水）。
- `delta`：增减量，非 0，`-1000000000..=1000000000`；结果 < 0 时拒绝（不能把库存调成负数）→ `400 INVALID_STOCK`，`details: {stock_qty, delta}`；成功写 `adjust` 流水。
- 两者都缺或同时给 → `400 INVALID_STOCK_UPDATE`；`delta=0` → `400 INVALID_STOCK_UPDATE`。
- 物料不存在 → `404 PART_NOT_FOUND`。响应为更新后的完整 `Part`（含三数）。

### `GET /api/parts/{id}/stock-movements?limit=50` → `StockMovementsResponse`

按 `id desc` 返回最近流水，`limit` 默认 50，范围 1..=200。物料不存在 → `404 PART_NOT_FOUND`。

```json
{
  "items": [
    {
      "id": 12, "batch_id": "0d6f...", "part_id": 5, "project_id": 2,
      "project_name": "BMS-GPS-V1.0", "delta": -4, "kind": "consume",
      "note": "首件装配", "created_at": "2026-12-30T08:00:00.000Z"
    }
  ]
}
```

`kind`：`set`（设为绝对值）、`adjust`（增减）、`consume`（装配扣减）、`unconsume`（撤销扣减恢复）。`delta` 正数入库、负数出库。同一批扣减/撤销共享 `batch_id`。

### `POST /api/projects/{id}/consume` → `ConsumeResponse`

请求体可选：`{ "allow_negative": false, "note": "首件装配" }`（空 body 等价于 `{}`）。

- 工程必须 `active` 且未扣减；已扣减 → `409 PROJECT_CONSUMED`；工程不存在 → `404 PROJECT_NOT_FOUND`；BOM 为空 → `400 EMPTY_BOM`。
- 按物料聚合本工程全部 BOM 行数量；任一物料 `stock_qty < 需求` 记为缺口。
- `allow_negative=false`（默认）且存在缺口 → `409 INSUFFICIENT_STOCK`，`details.shortages: [{part_id, value, package, required, stock_qty, shortage}]`，**整个事务回滚，不部分扣减**。
- `allow_negative=true` → 仍执行扣减（库存可为负），响应 `shortages` 记录实际缺口。
- 成功：逐物料 `stock_qty -= 需求` 并写 `consume` 流水（同 `batch_id`、`project_id` 指向本工程），工程 `stock_consumed=1, consumed_at=now`。

```json
{
  "project_id": 2, "batch_id": "uuid", "consumed_at": "2026-12-30T08:00:00.000Z",
  "lines": 26, "total_qty": 36, "allow_negative": false, "shortages": []
}
```

### `POST /api/projects/{id}/unconsume` → `UnconsumeResponse`

按该工程最近一次 `consume` 批次把库存加回去，并写 `unconsume` 流水；工程 `stock_consumed=0, consumed_at=null`，BOM 解锁。

- 未扣减 → `409 PROJECT_NOT_CONSUMED`；找不到扣减流水 → `409 CONSUME_BATCH_NOT_FOUND`。
- 响应：`{ "project_id": 2, "restored_batch_id": "uuid", "new_batch_id": "uuid", "restored_lines": 26, "restored_qty": 36 }`。
- 删除已扣减的工程**不会**自动返还库存，请先撤销扣减。

---

## 9. 设置与 MCP

### `GET /api/settings` → `SettingsResponse`

```json
{
  "site_name": "BOM 配件库",
  "mcp_enabled": false,
  "mcp_token": "",
  "version": "0.3.0",
  "mcp_endpoint": "/mcp"
}
```

默认：站点名「BOM 配件库」，MCP 关闭，令牌为空（**不会自动生成**）。

### `PATCH /api/settings` → `SettingsResponse`

请求：`{ "site_name"?: "我的物料库", "mcp_enabled"?: true }`（字段可选）。
`site_name` trim 后 1..=60 字符，空 → `400 SITE_NAME_REQUIRED`，超长 → `400 SITE_NAME_TOO_LONG`。站点名用于前端顶栏与浏览器标题。

### `POST /api/settings/mcp-token/rotate` → `SettingsResponse`

生成并立即启用新令牌（`bom_mcp_` + 32 位小写十六进制），旧令牌立刻失效；响应里 `mcp_token` 为明文（仅此接口与 `GET /api/settings` 返回）。

### `GET /api/settings/mcp-info` → `McpInfoResponse`

```json
{
  "enabled": true,
  "endpoint_path": "/mcp",
  "protocol_version": "2025-03-26",
  "server_name": "bomcenter",
  "server_version": "0.3.0",
  "tools": [
    { "name": "search_parts", "description": "...", "inputSchema": { "type": "object" }, "readOnly": true }
  ]
}
```

`tools` 与 MCP `tools/list` 的 `name`/`description`/`inputSchema` 一致（另有 `readOnly`），供设置页展示与生成客户端样例。

### MCP 端点 `POST /mcp`（同时挂载 `POST /api/mcp`）

JSON-RPC 2.0、无状态 Streamable HTTP，响应 `application/json`；协议版本 `2025-03-26`。

- 鉴权：`Authorization: Bearer <token>` 或 `X-API-Key: <token>`；
- MCP 关闭 → `403 MCP_DISABLED`；未生成令牌或令牌不匹配 → `401 MCP_UNAUTHORIZED`；
- 通知（无 `id` 或 `notifications/*`）→ `202` 无 body；`GET /mcp` → `405`（`Allow: POST, OPTIONS`）；`OPTIONS /mcp` → `204` + CORS 头；
- 工具业务失败用 `result.isError=true`，协议层仍为成功；未知方法 `-32601`、非法 JSON `-32700`、`tools/call` 缺 `name` `-32602`。

完整工具清单、参数、返回结构与客户端配置见 [MCP.md](MCP.md)。

---

## 10. 工程图片资产

嘉立创专业版 `.epro2` 包内的 `IMAGE/<docUuid>.webp`（或 png/jpg）会在导入时提取为工程图片资产：按记录流 `DOCHEAD` + `META.title` 映射为 `schematic`（`SCH_PAGE`/`SCH`）、`pcb`（`PCB`）、`panel`（`PANEL`）或 `other`，名称为文档标题。

### 导入阶段

- `POST /api/import/preview` 的 `PreviewResponse.assets` 给出 `PreviewAsset[]`；
- `GET /api/import/preview-asset/{token}/{key}` → 图片字节，`Content-Type` 按扩展名（`image/webp` / `image/png` / `image/jpeg`），`Cache-Control: private, max-age=600`，`X-Content-Type-Options: nosniff`；
- token 非法 → `400 INVALID_TOKEN`；key 非法（含 `..` 或非法字符）→ `400 INVALID_ASSET_KEY`；不存在/已过期 → `404 ASSET_NOT_FOUND`。

### 工程阶段

`GET /api/projects/{id}` 返回 `assets: ProjectAssetMeta[]`：

```json
{
  "id": 1, "project_id": 2, "kind": "schematic", "name": "P1",
  "doc_uuid": "4e79300142a1fa2a", "mime": "image/webp",
  "width": 1920, "height": 1360, "byte_size": 284416,
  "created_at": "2026-12-30T08:00:00.000Z"
}
```

`GET /api/projects/{id}/assets/{asset_id}` → 图片字节，`Content-Type: <mime>`、`Content-Disposition: inline`、`Cache-Control: private, max-age=3600`、`X-Content-Type-Options: nosniff`；工程或资产不存在 → `404 ASSET_NOT_FOUND`。

限制：单张 ≤ 2MB、合计 ≤ 12MB、最多 30 张；超限图片被跳过（不报错）。CSV/Excel 导入没有资产。

---

## 11. 类型定义位置

- Rust：`crates/bomcenter/src/api_types.rs`（响应/请求结构的唯一权威定义）
- 前端：`web/src/api/types.ts`（与 Rust 结构保持一致）
- 领域规则：`crates/bomcenter/src/domain/*`
