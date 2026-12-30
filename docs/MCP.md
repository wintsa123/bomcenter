# MCP 接口（给 AI 用的物料库 / 库存 / BOM 能力）

bomcenter（0.2.0 起）内置一个 **MCP（Model Context Protocol）** 服务端，让外部 AI（Claude Desktop、Cursor、Codex、Workspace Assistant、自写 Agent……）直接查询物料库、库存余量、已有工程 BOM，并在设计新板子时：

- 先看家底（有哪些物料、各剩多少可用量）；
- 用 `check_bom` 校验一份新 BOM 够不够，缺料时用 `find_alternatives` 找库存替代料；
- 用 `save_draft_bom` 把 AI 给出的 BOM 保存为**草稿工程**（不扣库存、不创建新物料），由人在网页端确认后转为正式工程。

> 设计目标：**避免重复购买元器件**。AI 先查库存、优先选可用量充足的已有物料；确实没有的才建议采购。

---

## 1. 端点与开关

| 项目 | 值 |
| --- | --- |
| 端点 | `POST <站点地址>/mcp`（同时挂载 `POST <站点地址>/api/mcp`） |
| 传输 | 无状态 Streamable HTTP，JSON-RPC 2.0，请求/响应均为 `application/json` |
| 协议版本 | `2025-03-26`（`initialize` 响应中返回） |
| 服务端标识 | `serverInfo.name = "bomcenter"`，`version = 0.2.1`（随版本变化） |
| 默认状态 | **关闭**，且**不自动生成令牌**（需在「设置 → MCP 接入」里开启并生成） |

在网页端「设置 → MCP 接入」可以：

- 打开/关闭 MCP 服务（`PATCH /api/settings { mcp_enabled }`）；
- 生成/轮换访问令牌（`POST /api/settings/mcp-token/rotate`，形如 `bom_mcp_` + 32 位小写十六进制）；轮换后旧令牌立刻失效；
- 复制现成的客户端配置 JSON、Prompt 模板与 curl 示例。

对应的管理 API（见 [API.md](API.md) 第 9 节）：

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/api/settings` | `{site_name, mcp_enabled, mcp_token, version, mcp_endpoint}` |
| PATCH | `/api/settings` | `{site_name?, mcp_enabled?}` |
| POST | `/api/settings/mcp-token/rotate` | 生成并启用新令牌，返回明文 |
| GET | `/api/settings/mcp-info` | 端点路径、协议版本、工具清单（`name`/`description`/`inputSchema`/`readOnly`） |

---

## 2. 鉴权

每个 `POST /mcp` 请求都要带令牌，两种头任选其一：

```
Authorization: Bearer bom_mcp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx
```

```
X-API-Key: bom_mcp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx
```

| 情况 | HTTP | JSON-RPC / 错误体 |
| --- | --- | --- |
| MCP 服务关闭 | `403` | `{"error":{"code":"MCP_DISABLED","message":"MCP 服务已关闭，请在设置中开启"}}` |
| 未带令牌 / 令牌不匹配 / 尚未生成令牌 | `401` | `{"error":{"code":"MCP_UNAUTHORIZED","message":"..."}}` |
| 非法 JSON | `400` | JSON-RPC `-32700` |
| 未知方法 | `200` | JSON-RPC `-32601` |
| `tools/call` 缺 `name` 或未知工具 | `200` | JSON-RPC `-32602` / 工具结果 `isError=true` |
| 工具业务失败（参数错、未找到、重名等） | `200` | `result.isError = true`，`content[0].text` 为错误信息，`structuredContent.error` 含 `code`/`message`/`details` |
| 通知（无 `id` 或 `notifications/*`） | `202` | 无 body |
| `GET /mcp` | `405` | `Allow: POST, OPTIONS`（不提供 SSE 流） |
| `OPTIONS /mcp` | `204` | 带 `Access-Control-Allow-Origin: *`、`Access-Control-Allow-Headers: authorization, content-type, x-api-key, mcp-session-id`、`Access-Control-Allow-Methods: POST, GET, OPTIONS` |

> 令牌等同于站点写权限（可保存草稿工程），请勿写进前端代码或公开仓库；怀疑泄露时在设置页轮换。

---

## 3. 协议

支持的方法：

| 方法 | 说明 |
| --- | --- |
| `initialize` | 返回 `protocolVersion: "2025-03-26"`、`capabilities: { tools: { listChanged: false } }`、`serverInfo`、`instructions`（给模型的使用说明） |
| `notifications/initialized` | 通知，返回 `202` |
| `ping` | 返回 `{}` |
| `tools/list` | 返回 `{ tools: [{ name, description, inputSchema }] }` |
| `tools/call` | 入参 `{ name, arguments }`，返回 `{ content: [{ type: "text", text }], structuredContent: <JSON>, isError: false }` |
| `resources/list` | 返回空列表（未提供资源） |
| `prompts/list` | 返回空列表（未提供 prompt 资源；使用 Prompt 模板见第 6 节） |

示例（`initialize`）：

```bash
curl -sS -X POST http://127.0.0.1:18086/mcp \
  -H 'Authorization: Bearer bom_mcp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx' \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}'
```

```json
{
  "jsonrpc": "2.0", "id": 1,
  "result": {
    "protocolVersion": "2025-03-26",
    "capabilities": { "tools": { "listChanged": false } },
    "serverInfo": { "name": "bomcenter", "version": "0.2.1" },
    "instructions": "..."
  }
}
```

示例（`tools/call`）：

```bash
curl -sS -X POST http://127.0.0.1:18086/mcp \
  -H 'X-API-Key: bom_mcp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx' \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search_parts","arguments":{"q":"10k","in_stock_only":true,"limit":5}}}'
```

```json
{
  "jsonrpc": "2.0", "id": 2,
  "result": {
    "content": [{ "type": "text", "text": "{\"total\":3,\"returned\":3,\"items\":[...]}" }],
    "structuredContent": { "total": 3, "returned": 3, "items": [ ... ] },
    "isError": false
  }
}
```

批量请求（JSON 数组）按顺序逐条处理，响应中只包含有 `id` 的条目。

---

## 4. 库存口径（与网页端、API 完全一致）

| 概念 | 字段 | 含义 |
| --- | --- | --- |
| 现有库存 | `stock_qty` | 手头实物数量（≥ 0）。只能由库存调整或装配扣减/撤销改变 |
| 已占用 | `reserved_qty` | 所有 `status='active'` 且 `stock_consumed=0` 的工程 BOM 用量合计（草稿不占、已扣减不占） |
| 可用量 | `available_qty` | `stock_qty - reserved_qty`，**可为负**（表示超占/缺料） |
| 草稿工程 | `status='draft'` | 不占用库存；可自由改 BOM；转正式后开始占用 |
| 已扣减工程 | `stock_consumed=true` | 装配时已从现有库存扣除；不再占用、BOM 锁定、缺料数为 0 |

**选料规则**：优先 `available_qty > 0` 的物料；`available_qty <= 0` 视为不可用（即使 `stock_qty > 0`，也被其他正式工程占用了）。

MCP 的写操作只有 `save_draft_bom`：它**只匹配已有物料**，不创建新物料、不扣库存、不占用库存（草稿）。要真正扣库存，需人在网页端把草稿转为正式工程并点「装配扣减」。

---

## 5. 工具清单（9 个）

所有工具返回 `structuredContent` 为 JSON 对象；失败时 `isError=true`，`content[0].text` 是错误信息。

### 5.1 `inventory_overview`

库存总览：家底统计 + 缺料 Top 清单。**开始设计前先调用它。**

参数：无（`{}`）。

返回（主要字段）：

| 字段 | 说明 |
| --- | --- |
| `site` / `generated_at` | 站点名与生成时间 |
| `stats` | `{parts, projects, bom_items, used_parts, unused_parts, total_stock, low_stock_parts, draft_projects}` |
| `categories` | `[{id, name, part_count}]` |
| `low_stock_parts` | 可用量 ≤ 0 的物料前 12 个：`{part_id, value, package, stock_qty, reserved_qty, available_qty, used_by_projects: ["工程名"]}` |
| `active_projects_with_shortage` | 有缺料的正式工程：`[{project_id, name, shortage_count, stock_consumed}]` |
| `draft_projects` | 草稿工程数 |
| `stock_semantics` | 库存三数口径说明 |
| `next_steps` | 推荐后续动作提示 |

### 5.2 `search_parts`

按关键词/分类/品牌/封装/属性搜索已有物料，返回库存三数与所属工程。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `q` | string | 关键词（匹配规格、MPN、品牌、立创料号、描述） |
| `category` | string | 分类名称或分类 id（如 `电容`、`电阻`、`2`） |
| `manufacturer` | string | 品牌/厂商（如 `YAGEO`、`TI`） |
| `package` | string | 封装（如 `0603`） |
| `attrs` | object | 属性等值筛选，如 `{"voltage_rating":"16V"}` |
| `in_stock_only` | bool | `true` = 只返回可用量 > 0 的物料 |
| `limit` | int | 1..=50，默认 20 |
| `sort` | string | `available`（默认，可用量降序）\| `stock` \| `updated_at` \| `value` \| `usage_count` |

返回：`{ total, returned, page, page_size, items: [SlimPart], note }`。

`SlimPart`：`{part_id, value, package, mpn, manufacturer, supplier_part, category, stock_qty, reserved_qty, available_qty, attributes: {key: value}, used_by: [{project_id, project_name, qty, designators, status, consumed}]}`。

### 5.3 `get_part`

查看单颗物料完整信息（含 `used_by`、属性、数据手册）。

| 参数 | 说明 |
| --- | --- |
| `part_id` | 物料 id（优先） |
| `supplier_part` | 立创料号 |
| `mpn` | 厂商型号 |

三者至少给一个。返回：`{ found: bool, part?: FullPart }`（未找到时 `found=false`，`part` 省略）。`FullPart` 含 `slim_part` 全部字段 + `datasheet_url`、`attributes_detail`、`used_by`。
`FullPart` 字段：`{part_id, value, package, mpn, manufacturer, supplier, supplier_part, category, category_id, description, datasheet_url, stock_qty, reserved_qty, available_qty, attributes: {key: value}, attributes_detail: [...], used_by: [...], created_at, updated_at}`。

### 5.4 `find_alternatives`

为某颗物料（或某个规格）找**库存替代料**：同规格/同封装/同 MPN 的已有物料，按可用量排序，带替代理由。

| 参数 | 说明 |
| --- | --- |
| `part_id` | 目标物料 id（优先） |
| `value` + `package` | 没有 part_id 时按规格+封装找 |
| `limit` | 1..=20，默认 8 |

返回：`{ found, target?, alternatives: [{part_id, value, package, mpn, manufacturer, supplier_part, category, stock_qty, reserved_qty, available_qty, used_by_projects: ["工程名"], reason}], message?, note }`。`reason` 为中文说明，如「同 MPN」「同规格同封装」「同封装（参数不同，需核对规格）」。

### 5.5 `list_projects`

列出工程（含草稿/待装配/已扣减、缺料行数、图片资产数）。

| 参数 | 说明 |
| --- | --- |
| `include_drafts` | bool，默认 `true`；`false` 时只列正式工程 |

返回：`{ count, projects: [{project_id, name, description, status, stock_consumed, consumed_at, source_type, line_count, part_count, total_qty, category_count, asset_count, shortage_count, updated_at}], note }`。

### 5.6 `get_project_bom`

查看某个工程的 BOM 明细（每行含物料、位号、用量、库存三数）。

| 参数 | 说明 |
| --- | --- |
| `project_id` | 工程 id |
| `project_name` | 工程名称（不区分大小写） |

返回：`{ project: {project_id, name, description, status, stock_consumed, consumed_at, source_type, line_count, part_count, total_qty, category_count, asset_count, shortage_count, updated_at}, items: [{item_id, part_id, value, package, mpn, manufacturer, supplier_part, category, designators, qty, note, assembly, confirm_status, stock_qty, reserved_qty, available_qty}], assets: [{id, kind, name, doc_uuid, mime, width, height, byte_size}] }`。

### 5.7 `check_bom`（只读校验）

校验一份新 BOM 是否可用现有库存满足：逐行匹配已有物料，返回够/缺口/未匹配/可替代料。**只读**，不写任何数据、不占库存。

| 参数 | 说明 |
| --- | --- |
| `items` | **必填**，1..=500 行；每行见下方 schema |
| `allow_alternatives` | bool，默认 `true`；缺料时是否返回替代料建议 |

`items` 每行：

```json
{
  "value": "10kΩ",          // 规格（必填其一：value / mpn / supplier_part）
  "package": "0603",         // 封装（建议给，用于精确匹配）
  "mpn": "RC0603FR-0710KL",  // 厂商型号
  "supplier_part": "C25804", // 立创料号（最优先匹配）
  "qty": 2,                  // 用量，1..=1000000，默认 1
  "designators": "R1,R2",    // 位号（可选）
  "category": "电阻"          // 分类名（可选，辅助匹配）
}
```

匹配顺序：`supplier_part` → `mpn` → `value + package` → `value`。

返回：

```json
{
  "summary": {
    "total_lines": 5, "enough_lines": 3, "shortage_lines": 1, "unmatched_lines": 1,
    "total_qty": 12, "shortage_qty": 7
  },
  "lines": [
    {
      "input": { "value": "10kΩ", "package": "0603", "qty": 2 },
      "status": "enough",              // enough | shortage | unmatched
      "matched_by": "value_package",   // supplier_part | mpn | value_package | value
      "part": { /* SlimPart */ },
      "available_before": 97,
      "available_after": 95,
      "shortage_qty": 0,
      "alternatives": []               // 缺料时的库存替代料（同 find_alternatives 的元素）
    },
    {
      "input": { "value": "不存在的料", "qty": 1 },
      "status": "unmatched",
      "message": "库存中没有匹配的物料",
      "similar_in_stock": []
    }
  ],
  "notes": [ "..." ]
}
```

`check_bom` 在同一份 BOM 内**逐行扣减** `available_qty` 模拟占用（仅计算，不落库），所以同一物料出现在多行时会累计判断。`enough`/`shortage` 行带 `matched_by`、`part`、`available_before`、`available_after`、`shortage_qty`、`alternatives`；`unmatched` 行带 `message`、`similar_in_stock`。`shortage_qty` 为各行缺口之和。

### 5.8 `save_draft_bom`（唯一写工具）

把 AI 给出的新 BOM 保存为**草稿工程**（`status=draft`，`source_type=mcp`）。

- **只匹配已有物料**：匹配不到的行不创建物料，原样进入 `unmatched_lines`；
- **不扣库存、不占用库存**（草稿不占）；
- 工程名不能与已有工程重名（不区分大小写）→ 重名时 `isError=true`，`code=PROJECT_NAME_EXISTS`；
- 同物料多行自动合并（位号并集、数量相加）。

| 参数 | 说明 |
| --- | --- |
| `project_name` | **必填**，草稿工程名称（trim 后 1..=100 字符） |
| `description` | 可选，工程说明 |
| `note` | 可选，附加备注（追加到说明） |
| `items` | **必填**，1..=500 行（schema 同 `check_bom`） |

返回：

```json
{
  "project_id": 7,
  "project_name": "BMS-GPS-V1.0 改版",
  "status": "draft",
  "lines_created": 18,
  "lines_merged": 2,
  "matched_lines": 20,
  "unmatched_lines": [
    { "value": "TPS5430", "package": "SOIC-8", "mpn": null, "supplier_part": null, "designators": null, "qty": 1,
      "message": "库存中没有匹配的物料；草稿未写入该行，请采购或在网页端新建物料后再补行" }
  ],
  "shortages": [ { "part_id": 5, "value": "10kΩ", "package": "0603", "required": 10, "available_qty": 3, "shortage": 7 } ],
  "shortage_qty": 7,
  "message": "已保存为草稿工程（不占用库存、未扣减库存）。请在网页端「工程 BOM」确认后转为正式工程，正式工程会占用库存并在装配时扣减。",
  "next_steps": [ "打开网页端「工程 BOM」查看草稿工程", "补齐未匹配的物料后点击「转为正式」", "装配时在工程详情点击「装配扣减库存」" ]
}
```

### 5.9 `get_guides`

使用指南：库存口径、推荐工作流、规则、示例 Prompt、工具摘要。第一次接入建议先调用。

参数：无（`{}`）。

返回：`{ server: {name, version, protocol_version, endpoint, auth}, stock_semantics: {stock_qty, reserved_qty, available_qty, draft}, workflow: [...], rules: [...], prompt_example, tool_summary: [...] }`。

---

## 6. 客户端配置样例

### 6.1 通用 `mcpServers` JSON（Claude Desktop / Cursor / 多数客户端）

把 `<站点地址>` 换成你的实际地址（如 `http://192.168.2.108:18086`），`<令牌>` 换成设置页里复制的令牌：

```json
{
  "mcpServers": {
    "bomcenter": {
      "type": "http",
      "url": "http://192.168.2.108:18086/mcp",
      "headers": {
        "Authorization": "Bearer bom_mcp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
      }
    }
  }
}
```

- 只支持 `X-API-Key` 的客户端：把 `headers` 换成 `{ "X-API-Key": "bom_mcp_..." }`；
- 部分客户端用 `"transport": "streamable-http"` 代替 `"type": "http"`；URL 也兼容 `/api/mcp`；
- 反向代理 / 子路径部署时：站点 `BOM_BASE_PATH=/bom` 时端点为 `http://host/bom/mcp`（设置页会显示实际地址）。

### 6.2 Codex / 命令行 Agent

```toml
# ~/.codex/config.toml
[mcp_servers.bomcenter]
url = "http://192.168.2.108:18086/mcp"
bearer_token_env_var = "BOMCENTER_MCP_TOKEN"
```

```bash
export BOMCENTER_MCP_TOKEN='bom_mcp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx'
```

### 6.3 直接用 curl 调试

```bash
TOKEN='bom_mcp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx'
BASE='http://127.0.0.1:18086'

# 工具清单
curl -sS -X POST "$BASE/mcp" -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | python3 -m json.tool

# 库存总览
curl -sS -X POST "$BASE/mcp" -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"inventory_overview","arguments":{}}}' \
  | python3 -c 'import sys,json; print(json.load(sys.stdin)["result"]["content"][0]["text"])'

# 校验一份新 BOM
curl -sS -X POST "$BASE/mcp" -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"check_bom","arguments":{"items":[{"value":"10kΩ","package":"0603","qty":2},{"value":"100nF","package":"0603","qty":5}]}}}' \
  | python3 -c 'import sys,json; print(json.load(sys.stdin)["result"]["content"][0]["text"])'
```

---

## 7. 推荐工作流与 Prompt 模板

给 Agent 的系统提示 / 任务提示可以这样写：

```text
你是硬件设计助手，可以使用 bomcenter 的 MCP 工具查询我的元器件库存。
设计新电路或列出新 BOM 时必须遵守：
1. 开始前先调用 inventory_overview 和 get_guides，了解现有物料与库存口径；
2. 选料时优先用 search_parts 找 available_qty > 0 的已有物料，不要重复购买已有器件；
3. 每份新 BOM 先用 check_bom 校验；缺料时用 find_alternatives 找库存替代料，仍缺的才标注「需采购」；
4. 不要编造物料参数；以工具返回的 stock_qty / reserved_qty / available_qty 为准；
5. 需要落库时调用 save_draft_bom 保存为草稿工程（不扣库存、不建新物料），并在回复里说明哪些行未匹配、哪些缺料；
6. 最终输出：BOM 表（位号、规格、封装、数量、匹配到的库存物料/可用量、是否需采购）+ 缺料与替代建议。
```

推荐调用顺序：

1. `inventory_overview` → 了解家底与缺料；
2. `search_parts` / `get_part` / `find_alternatives` → 为每个功能选已有物料；
3. `check_bom` → 校验整份 BOM（同一物料多行会累计占用）；
4. 调整设计直到 `shortage_lines=0`（或把缺口明确标注为需采购）；
5. `save_draft_bom` → 存为草稿工程，人在网页端「工程 BOM」核对后转正式。

---

## 8. 错误处理

工具业务失败统一为：

```json
{
  "jsonrpc": "2.0", "id": 3,
  "result": {
    "content": [{ "type": "text", "text": "..." }],
    "structuredContent": { "error": { "code": "PROJECT_NAME_EXISTS", "message": "...", "details": {} } },
    "isError": true
  }
}
```

常见错误码：

| code | 场景 |
| --- | --- |
| `INVALID_ARGUMENTS` | 参数缺失/类型不对（如 `items` 为空、`qty` 越界、`project_name` 为空） |
| `PROJECT_NAME_EXISTS` | `save_draft_bom` 的工程名与已有工程重名（`details.existing_project_id`） |
| `PROJECT_NOT_FOUND` | `get_project_bom` 找不到工程 |
| `PART_NOT_FOUND` | `get_part` / `find_alternatives` 找不到物料 |
| `MCP_DISABLED` / `MCP_UNAUTHORIZED` | HTTP 层 403 / 401，见第 2 节 |

---

## 9. 安全与边界

- MCP 只有只读查询 + 保存草稿工程；**不能**改库存、扣库存、改已有工程、删数据、创建物料。
- 草稿工程不占用库存、不参与缺料占用；只有人在网页端转正式（`PATCH /api/projects/{id} {status:'active'}`）后才占用库存。
- 令牌保存在 `settings` 表（明文，SQLite 内）；`GET /api/settings` 会返回明文供设置页展示，请保护好 `/api/*` 的访问（建议只在内网使用或前置认证代理）。
- 工具调用日志不落库；排查问题可看容器日志（`docker compose logs -f bomcenter`）。
