# HTTP API 参考

所有接口由后端直接提供，默认地址 `http://<host>:18086`（容器内 `8080`），路径前缀 `/api`。
请求与响应均为 JSON（导入预览上传为 `multipart/form-data`），UTF-8 编码。
前端与后端同源，无需 CORS。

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
| 400 | 请求参数/文件格式错误（`INVALID_*`、`EMPTY_PART`、`UNKNOWN_ATTRIBUTE` 等） |
| 404 | 资源不存在（`*_NOT_FOUND`） |
| 409 | 业务冲突（重名、重复物料、被引用等） |
| 413 | 上传文件超过 `BOM_MAX_UPLOAD_MB`（`FILE_TOO_LARGE`） |
| 415 | 不支持的上传格式（`UNSUPPORTED_EPRJ2`、`UNSUPPORTED_MEDIA_TYPE`） |
| 500 | `INTERNAL_ERROR`，详细信息只记录在服务日志 |

常见业务错误码：`CATEGORY_NAME_EXISTS`、`CATEGORY_IN_USE`、`ATTRIBUTE_KEY_EXISTS`、`PART_DUPLICATE`、`PART_IN_USE`、`PART_CONFLICT`、`PART_REQUIRED`、`PROJECT_NAME_EXISTS`、`PROJECT_NAME_REQUIRED`、`PROJECT_NAME_TOO_LONG`、`PROJECT_NOT_FOUND`、`ITEM_NOT_FOUND`、`INVALID_QTY`、`INVALID_ID`、`INVALID_QUERY`、`INVALID_REQUEST`。

## 1. 健康检查

### `GET /api/health`

```json
{ "status": "ok", "version": "0.1.0", "time": "2026-12-30T04:31:33.700Z" }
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
    { "project_id": 1, "project_name": "BMS-GPS-V1.0", "qty": 3, "designators": "C1,C2,C3" }
  ],
  "created_at": "2026-12-30T04:31:50.779Z",
  "updated_at": "2026-12-30T04:31:50.779Z"
}
```

- `attributes` 按属性定义 `sort_order, id` 排序；`value_text` 为原始文本，`value_num` 仅数值属性有值（已换算到基本单位：V、A、Ω、F、H、W、Hz、%）。
- `usage` 按工程聚合：`qty` 为该工程下该物料所有 BOM 行数量之和，`designators` 为位号并集（自然排序、英文逗号分隔）。
- `supplier_part` 存储时去空白并转大写。

### `GET /api/parts` → `PartListResponse`

```json
{ "items": [ /* Part */ ], "total": 27, "page": 1, "page_size": 50 }
```

查询参数（可任意组合）：

| 参数 | 说明 |
| --- | --- |
| `q` | 在 `value`、`mpn`、`manufacturer`、`supplier_part`、`description` 上模糊匹配（ASCII 不区分大小写） |
| `category_id` | 一个或多个分类 id，重复参数或逗号分隔；同键多值 OR |
| `manufacturer` | 品牌/厂家，重复参数或逗号分隔；同键多值 OR |
| `package` | 封装，重复参数或逗号分隔；同键多值 OR |
| `project_id` | 只返回被该工程 BOM 使用的物料 |
| `unused=true` | 只返回未被任何工程使用的物料 |
| `used=true` | 只返回被至少一个工程使用的物料（`unused` 优先） |
| `attr` | 属性筛选，可重复，格式 `key:op:value`；条件之间为 AND |
| `sort` | `updated_at`（默认）\| `value` \| `category` \| `manufacturer` \| `supplier_part` \| `usage_count` |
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
```

未知属性 key → `400 UNKNOWN_ATTRIBUTE`；格式错误 → `400 INVALID_ATTR_FILTER`；非法分类 id/sort/page → `400 INVALID_QUERY`。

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
  "attributes": { "voltage_rating": "50V", "tolerance": "±10%" }
}
```

- `category_id` 省略时根据 value/description 自动归类（默认「机电/其他」）；显式给出但不存在 → `404 CATEGORY_NOT_FOUND`。
- 按去重键查找（见 [DATA_MODEL.md](DATA_MODEL.md)）：已存在则**只补齐空字段、只添加缺失属性**，不覆盖已有值；返回 `reused: true`。新建返回 `reused: false`。
- `attributes` 的 key 必须是已存在的属性定义，否则 `400 UNKNOWN_ATTRIBUTE`；值为 `null` 或 `""` 表示不写入/删除。
- 响应：`{ "part": Part, "reused": false }`。

### `GET /api/parts/{id}` → `Part`

不存在 → `404 PART_NOT_FOUND`。

### `PATCH /api/parts/{id}` → `PartSaveResponse`

请求为 `PartInput` 的任意子集；`null`/省略的字段保持不变，空字符串清空该文本字段（`value`/`mpn`/`supplier_part` 至少保留一个非空，否则 `400 EMPTY_PART`）。
`attributes` 语义：出现的 key 更新，值为 `null`/`""` 删除，未出现的 key 保持不变。
更新后重新计算去重键；与其它物料冲突 → `409 PART_DUPLICATE`，`details.existing_id` 为冲突物料 id。

### `DELETE /api/parts/{id}?force=true` → `204`

- 未被任何 BOM 行引用：直接删除。
- 被引用且 `force` 不为 `true`：`409 PART_IN_USE`，`details.projects` 为按工程聚合的 `{project_id, project_name, qty}`。
- `force=true`：同一事务内删除引用它的全部 BOM 行，再删除物料（受影响工程更新 `updated_at`）。

---

## 5. 工程与 BOM 行

### 数据结构

`ProjectSummary`：

```json
{
  "id": 2, "name": "BMS-GPS-V1.0", "description": "", "source_type": "jlc_epro2",
  "source_file": "board.epro2", "line_count": 26, "part_count": 26,
  "total_qty": 36, "category_count": 7,
  "created_at": "...", "updated_at": "..."
}
```

`source_type` 取值：`manual`、`csv`、`xlsx`、`xls`、`xlsb`、`ods`、`jlc_epro2`、`jlc_epro`、`jlc_esch`、`jlc_eprj3`（由导入格式决定）。
`line_count`=BOM 行数，`part_count`=不同物料数，`total_qty`=数量合计，`category_count`=不同分类数。

`BomItem`：在 api 类型中包含 `id, project_id, part_id, designators, qty, note, assembly, confirm_status, created_at, updated_at`，以及完整 `part: Part`。

### 路由

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/api/projects` | 返回 **`ProjectSummary[]` 数组**（不是 `{items}`），按 `updated_at desc, id desc` |
| POST | `/api/projects` | `{name, description?}` → `201 ProjectSummary`；`source_type=manual`；名称 trim 非空、≤100、不区分大小写唯一，否则 `409 PROJECT_NAME_EXISTS`（`details.existing_project_id`） |
| GET | `/api/projects/{id}` | `{project: ProjectSummary, items: BomItem[]}`，按分类顺序、位号自然排序；不存在 `404 PROJECT_NOT_FOUND` |
| PATCH | `/api/projects/{id}` | `{name?, description?}` → `ProjectSummary` |
| DELETE | `/api/projects/{id}` | `204`，级联删除 BOM 行，物料保留 |
| GET | `/api/projects/{id}/export.csv` | CSV 文件（见下） |
| POST | `/api/projects/{id}/items` | 新增 BOM 行 → `200 BomItem` |
| PATCH | `/api/projects/{id}/items/{item_id}` | 修改/换料 → `200 BomItem` |
| DELETE | `/api/projects/{id}/items/{item_id}` | `204` |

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

- `part_id` 与 `new_part` 必须二选一（同给或都不给 → `400 PART_REQUIRED` / `PART_CONFLICT`）。`new_part` 的格式同 `PartInput`，走与 `POST /api/parts` 相同的去重复用逻辑。
- `designators` 会规范化（大写、展开区间、去重、自然排序）；`qty` 省略时取位号个数（无位号时为 1），显式提供时必须在 `0..=1000000`。
- 若该工程中已存在同一 `part_id` 的行：**合并**（位号并集、数量相加、备注用 `；` 拼接、装配/确认状态保留已有非空值），返回合并后的行。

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

- 只改传入字段；`designators` 自动规范化；`qty` 可改但不自动按位号数重算。
- 换料：`part_id` 或 `new_part`。`merge` 缺省 `true`：若同工程另有同物料行，则把当前行合并进那一行（当前行被删除，响应为合并后的行）；否则只改当前行的物料。`merge=false` 允许同物料出现多行。
- 行不存在或不属于该工程 → `404 ITEM_NOT_FOUND`；数量非法 → `400 INVALID_QTY`。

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
  "stats": { "parts": 27, "projects": 2, "bom_items": 53, "used_parts": 27, "unused_parts": 0 },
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
  "suggested_project_name": "BOM"
}
```

- `kind`：`table`（CSV/Excel）或 `jlc_project`（嘉立创工程）。
- `detected_format`：`csv`、`xlsx`、`xls`、`xlsb`、`ods`、`jlc_epro2`、`jlc_epro`、`jlc_esch`、`jlc_eprj3` 等。
- 表格类：`sheets`、`sheet`、`header_row`、`headers`、`mapping`、`preview_rows`（最多 20 行）有值，`items` 为 null。
- 嘉立创工程类：`items` 为分组后的 BOM 预览（最多 200 行，结构同 `preview_rows`，`source_ref` 可记录来源说明），`sheets=[]`、`sheet=null`、`header_row=null`、`headers=[]`、`mapping=null`、`attribute_columns=[]`、`preview_rows=[]`。
- `stats`：`row_count` 有效数据行数（嘉立创为合并前器件数）、`groups` 分组数、`designator_count` 位号并集数、`total_qty` 数量合计。
- `warnings`：`{row?, level, code, message}`；`row` 为数据行号（从 1 开始，与 `preview_rows[].row` 一致）。
- `mapping` 的列索引为 0 基；`attribute_columns` 为额外作为属性导入的列索引。`mapping` 中未映射字段为 `null`。
- 错误码：`INVALID_FILE`、`INVALID_SHEET`、`INVALID_HEADER_ROW`、`INVALID_MAPPING`、`INVALID_TOKEN`、`TOKEN_EXPIRED`、`TOO_MANY_ROWS`、`TOO_MANY_COLUMNS`、`TOO_MANY_SHEETS`、`TOO_MANY_LINES`、`UNSUPPORTED_EPRJ2`、`FILE_TOO_LARGE`、`UNSUPPORTED_MEDIA_TYPE`。

curl 示例：

```bash
curl -F 'file=@BOM-final-20261114.csv' http://127.0.0.1:18086/api/import/preview
curl -F 'file=@board.epro2' http://127.0.0.1:18086/api/import/preview
```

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
- `create` 遇同名工程（不区分大小写）→ `409 PROJECT_NAME_EXISTS`，`details.existing_project_id`；失败不删除暂存，可用同一 token 改模式重试。
- 提交在单个 SQLite 事务内完成；失败则回滚且保留暂存；成功后删除暂存文件。
- 若待导入行数为 0 → `400 NO_VALID_ROWS`。
- 单行数量非法 → `400 INVALID_QTY`。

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

完整规则见 [IMPORT_FORMATS.md](IMPORT_FORMATS.md)。

---

## 8. 类型定义位置

- Rust：`crates/bomcenter/src/api_types.rs`（响应/请求结构的唯一权威定义）
- 前端：`web/src/api/types.ts`（与 Rust 结构保持一致）
- 领域规则：`crates/bomcenter/src/domain/*`
