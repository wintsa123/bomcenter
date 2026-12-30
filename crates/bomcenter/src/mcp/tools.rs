//! 内置 MCP 工具的 schema 与实现。
//!
//! 设计约束（0.2.0 已确认）：
//! - MCP 只读查询 + **保存草稿工程**；不扣库存、不创建新物料；
//! - 所有工具都复用 `repo::*` 的既有查询逻辑，保证与网页端看到的数据一致；
//! - 库存判断统一用 `available_qty`（现有库存 − 已占用），已扣减工程不再占用。

use crate::api_types::{AttributeValue, McpToolInfo, Part};
use crate::error::AppError;
use crate::repo;
use crate::repo::parts::{PartListQuery, PartSort, StockFilter};
use crate::state::AppState;
use crate::util::now_iso;
use serde_json::{json, Map, Value};
use sqlx::{SqliteConnection, SqlitePool};
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// 参数解析辅助
// ---------------------------------------------------------------------------

fn arg_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|v| match v {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    })
    .filter(|s| !s.is_empty())
}

fn arg_i64(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
    })
}

fn arg_bool(args: &Value, key: &str, default: bool) -> bool {
    match args.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        ),
        _ => default,
    }
}

fn invalid_args(message: impl Into<String>) -> AppError {
    AppError::bad_request("INVALID_ARGUMENTS", message)
}

// ---------------------------------------------------------------------------
// 输出格式化
// ---------------------------------------------------------------------------

fn format_attribute(a: &AttributeValue) -> String {
    if a.unit.trim().is_empty() {
        a.value_text.clone()
    } else if a.value_text.ends_with(a.unit.trim()) {
        a.value_text.clone()
    } else {
        format!("{} {}", a.value_text, a.unit.trim())
    }
}

fn attributes_map(p: &Part) -> Map<String, Value> {
    let mut map = Map::new();
    for a in &p.attributes {
        map.insert(a.key.clone(), Value::String(format_attribute(a)));
    }
    map
}

fn usage_value(p: &Part) -> Value {
    Value::Array(
        p.usage
            .iter()
            .map(|u| {
                json!({
                    "project_id": u.project_id,
                    "project_name": u.project_name,
                    "qty": u.qty,
                    "designators": u.designators,
                    "status": u.project_status,
                    "consumed": u.consumed,
                })
            })
            .collect(),
    )
}

/// 精简物料（供 AI 阅读：不含时间戳等噪声字段，但保留库存三数、属性与所属工程）。
fn slim_part(p: &Part) -> Value {
    json!({
        "part_id": p.id,
        "value": p.value,
        "package": p.package,
        "mpn": p.mpn,
        "manufacturer": p.manufacturer,
        "supplier_part": p.supplier_part,
        "category": p.category_name,
        "stock_qty": p.stock_qty,
        "reserved_qty": p.reserved_qty,
        "available_qty": p.available_qty,
        "attributes": Value::Object(attributes_map(p)),
        "used_by": usage_value(p),
    })
}

/// 完整物料（get_part 用：补上描述、数据手册、分类 id 与时间戳）。
fn full_part(p: &Part) -> Value {
    let mut v = slim_part(p);
    if let Some(obj) = v.as_object_mut() {
        obj.insert("category_id".into(), json!(p.category_id));
        obj.insert("description".into(), json!(p.description));
        obj.insert("datasheet_url".into(), json!(p.datasheet_url));
        obj.insert("supplier".into(), json!(p.supplier));
        obj.insert("created_at".into(), json!(p.created_at));
        obj.insert("updated_at".into(), json!(p.updated_at));
        obj.insert(
            "attributes_detail".into(),
            Value::Array(
                p.attributes
                    .iter()
                    .map(|a| {
                        json!({
                            "key": a.key,
                            "label": a.label,
                            "unit": a.unit,
                            "data_type": a.data_type,
                            "value_text": a.value_text,
                            "value_num": a.value_num,
                        })
                    })
                    .collect(),
            ),
        );
    }
    v
}

fn summary_value(p: &crate::api_types::ProjectSummary) -> Value {
    json!({
        "project_id": p.id,
        "name": p.name,
        "description": p.description,
        "status": p.status,
        "stock_consumed": p.stock_consumed,
        "consumed_at": p.consumed_at,
        "source_type": p.source_type,
        "line_count": p.line_count,
        "part_count": p.part_count,
        "total_qty": p.total_qty,
        "category_count": p.category_count,
        "asset_count": p.asset_count,
        "shortage_count": p.shortage_count,
        "updated_at": p.updated_at,
    })
}

// ---------------------------------------------------------------------------
// 物料匹配（按 立创料号 → MPN → 值+封装 → 值 的顺序）
// ---------------------------------------------------------------------------

struct MatchQuery<'a> {
    supplier_part: Option<&'a str>,
    mpn: Option<&'a str>,
    value: Option<&'a str>,
    package: Option<&'a str>,
}

/// 在已有物料中查找匹配项；返回 `(part_id, matched_by)`。
async fn find_matching_part(
    conn: &mut SqliteConnection,
    q: &MatchQuery<'_>,
) -> Result<Option<(i64, &'static str)>, AppError> {
    if let Some(sp) = q.supplier_part {
        let norm = crate::domain::dedupe::normalize_supplier_part(sp);
        if !norm.is_empty() {
            let id: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM parts WHERE supplier_part = ? COLLATE NOCASE ORDER BY id ASC LIMIT 1",
            )
            .bind(&norm)
            .fetch_optional(&mut *conn)
            .await?;
            if let Some(id) = id {
                return Ok(Some((id, "supplier_part")));
            }
        }
    }
    if let Some(mpn) = q.mpn {
        let id: Option<i64> = if let Some(pkg) = q.package {
            sqlx::query_scalar(
                "SELECT id FROM parts WHERE mpn = ? COLLATE NOCASE AND package = ? COLLATE NOCASE \
                 ORDER BY id ASC LIMIT 1",
            )
            .bind(mpn)
            .bind(pkg)
            .fetch_optional(&mut *conn)
            .await?
        } else {
            sqlx::query_scalar(
                "SELECT id FROM parts WHERE mpn = ? COLLATE NOCASE ORDER BY id ASC LIMIT 1",
            )
            .bind(mpn)
            .fetch_optional(&mut *conn)
            .await?
        };
        if let Some(id) = id {
            return Ok(Some((id, "mpn")));
        }
    }
    if let Some(value) = q.value {
        let id: Option<i64> = if let Some(pkg) = q.package {
            sqlx::query_scalar(
                "SELECT id FROM parts WHERE value = ? COLLATE NOCASE AND package = ? COLLATE NOCASE \
                 ORDER BY id ASC LIMIT 1",
            )
            .bind(value)
            .bind(pkg)
            .fetch_optional(&mut *conn)
            .await?
        } else {
            sqlx::query_scalar(
                "SELECT id FROM parts WHERE value = ? COLLATE NOCASE ORDER BY id ASC LIMIT 1",
            )
            .bind(value)
            .fetch_optional(&mut *conn)
            .await?
        };
        if let Some(id) = id {
            return Ok(Some((id, "value")));
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// 替代料 / 相似料
// ---------------------------------------------------------------------------

fn alternative_score(target: &Part, cand: &Part) -> i64 {
    let same_value = !target.value.is_empty()
        && target.value.eq_ignore_ascii_case(&cand.value);
    let same_pkg = !target.package.is_empty()
        && target.package.eq_ignore_ascii_case(&cand.package);
    let same_mpn = !target.mpn.is_empty() && target.mpn.eq_ignore_ascii_case(&cand.mpn);
    if same_value && same_pkg {
        4
    } else if same_value {
        3
    } else if same_mpn {
        2
    } else if same_pkg {
        1
    } else {
        0
    }
}

fn alternative_reason(target: &Part, cand: &Part) -> &'static str {
    let same_value = !target.value.is_empty()
        && target.value.eq_ignore_ascii_case(&cand.value);
    let same_pkg = !target.package.is_empty()
        && target.package.eq_ignore_ascii_case(&cand.package);
    let same_mpn = !target.mpn.is_empty() && target.mpn.eq_ignore_ascii_case(&cand.mpn);
    if same_value && same_pkg {
        "同规格同封装"
    } else if same_value {
        "同规格（封装不同，需核对焊盘）"
    } else if same_mpn {
        "同 MPN"
    } else {
        "同封装（参数不同，需核对规格）"
    }
}

async fn alternatives_for(
    conn: &mut SqliteConnection,
    target: &Part,
    limit: usize,
) -> Result<Vec<Value>, AppError> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM parts WHERE id <> ? AND category_id = ? AND ( \
             (value <> '' AND value = ? COLLATE NOCASE) OR \
             (mpn <> '' AND mpn = ? COLLATE NOCASE) OR \
             (package <> '' AND package = ? COLLATE NOCASE) \
         ) ORDER BY id ASC LIMIT 60",
    )
    .bind(target.id)
    .bind(target.category_id)
    .bind(&target.value)
    .bind(&target.mpn)
    .bind(&target.package)
    .fetch_all(&mut *conn)
    .await?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut parts = repo::parts::load_parts(conn, &ids).await?;
    parts.sort_by(|a, b| {
        let a_ok = a.available_qty > 0;
        let b_ok = b.available_qty > 0;
        b_ok.cmp(&a_ok)
            .then_with(|| alternative_score(target, b).cmp(&alternative_score(target, a)))
            .then_with(|| b.available_qty.cmp(&a.available_qty))
            .then_with(|| a.id.cmp(&b.id))
    });
    parts.truncate(limit);
    Ok(parts
        .iter()
        .map(|p| {
            json!({
                "part_id": p.id,
                "value": p.value,
                "package": p.package,
                "mpn": p.mpn,
                "manufacturer": p.manufacturer,
                "supplier_part": p.supplier_part,
                "category": p.category_name,
                "stock_qty": p.stock_qty,
                "reserved_qty": p.reserved_qty,
                "available_qty": p.available_qty,
                "reason": alternative_reason(target, p),
                "used_by_projects": p.usage.iter().map(|u| u.project_name.clone()).collect::<Vec<_>>(),
            })
        })
        .collect())
}

/// 未匹配行的相似物料（按值 / MPN 模糊匹配），帮助 AI 发现“其实库里有”。
async fn similar_for_unmatched(
    conn: &mut SqliteConnection,
    value: Option<&str>,
    mpn: Option<&str>,
    limit: usize,
) -> Result<Vec<Value>, AppError> {
    let mut terms: Vec<String> = Vec::new();
    if let Some(v) = value {
        let t = v.trim();
        if !t.is_empty() {
            terms.push(t.to_string());
        }
    }
    if let Some(m) = mpn {
        let t = m.trim();
        if !t.is_empty() {
            terms.push(t.to_string());
        }
    }
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let mut ids: Vec<i64> = Vec::new();
    for term in terms.iter().take(2) {
        let like = format!("%{}%", term.replace('%', "").replace('_', ""));
        let found: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM parts WHERE value LIKE ? COLLATE NOCASE OR mpn LIKE ? COLLATE NOCASE \
             OR description LIKE ? COLLATE NOCASE ORDER BY id ASC LIMIT 20",
        )
        .bind(&like)
        .bind(&like)
        .bind(&like)
        .fetch_all(&mut *conn)
        .await?;
        ids.extend(found);
    }
    ids.sort_unstable();
    ids.dedup();
    ids.truncate(40);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut parts = repo::parts::load_parts(conn, &ids).await?;
    parts.sort_by(|a, b| {
        (b.available_qty > 0)
            .cmp(&(a.available_qty > 0))
            .then_with(|| b.available_qty.cmp(&a.available_qty))
            .then_with(|| a.id.cmp(&b.id))
    });
    parts.truncate(limit);
    Ok(parts.iter().map(slim_part).collect())
}

// ---------------------------------------------------------------------------
// BOM 输入解析（check_bom / save_draft_bom 共用）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct BomLineInput {
    value: Option<String>,
    package: Option<String>,
    mpn: Option<String>,
    supplier_part: Option<String>,
    qty: i64,
    designators: Option<String>,
    note: Option<String>,
}

impl BomLineInput {
    fn to_json(&self) -> Value {
        json!({
            "value": self.value,
            "package": self.package,
            "mpn": self.mpn,
            "supplier_part": self.supplier_part,
            "qty": self.qty,
            "designators": self.designators,
        })
    }
}

fn parse_bom_items(args: &Value) -> Result<Vec<BomLineInput>, AppError> {
    let Some(arr) = args.get("items").and_then(|v| v.as_array()) else {
        return Err(invalid_args("items 必须是数组，每项包含 value/mpn/supplier_part 之一与 qty"));
    };
    if arr.is_empty() {
        return Err(invalid_args("items 不能为空"));
    }
    if arr.len() > 500 {
        return Err(invalid_args("items 一次最多 500 行"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let value = arg_str(item, "value");
        let package = arg_str(item, "package");
        let mpn = arg_str(item, "mpn");
        let supplier_part = arg_str(item, "supplier_part");
        if value.is_none() && mpn.is_none() && supplier_part.is_none() {
            return Err(invalid_args(format!(
                "items[{i}] 至少要提供 value / mpn / supplier_part 之一"
            )));
        }
        let qty = match arg_i64(item, "qty") {
            Some(q) if (1..=1_000_000).contains(&q) => q,
            Some(q) => {
                return Err(invalid_args(format!(
                    "items[{i}].qty 必须在 1 到 1000000 之间，收到 {q}"
                )))
            }
            None => 1,
        };
        out.push(BomLineInput {
            value,
            package,
            mpn,
            supplier_part,
            qty,
            designators: arg_str(item, "designators"),
            note: arg_str(item, "note"),
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 工具 schema（tools/list 与 /api/settings/mcp-info 共用）
// ---------------------------------------------------------------------------

fn bom_item_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "value": { "type": "string", "description": "物料规格/值，例如 10uF、100nF、ESP32-S3-WROOM-1、10kΩ" },
            "package": { "type": "string", "description": "封装，例如 0603、SOT-23、LQFP-48" },
            "mpn": { "type": "string", "description": "厂商型号（MPN）" },
            "supplier_part": { "type": "string", "description": "立创商城料号（如 C25804）" },
            "qty": { "type": "integer", "minimum": 1, "description": "用量，缺省 1" },
            "designators": { "type": "string", "description": "位号，逗号分隔，例如 C1,C2,C3" },
            "note": { "type": "string", "description": "备注（仅 save_draft_bom 使用）" }
        }
    })
}

/// 全部 MCP 工具元信息（顺序即展示顺序）。
pub fn tool_infos() -> Vec<McpToolInfo> {
    vec![
        McpToolInfo {
            name: "inventory_overview".into(),
            description: "库存总览：物料/工程数量、总库存、缺料物料数、分类分布、当前缺料 Top 清单。开始设计前先调用它了解家底。".into(),
            input_schema: json!({ "type": "object", "properties": {} }),
            read_only: true,
        },
        McpToolInfo {
            name: "search_parts".into(),
            description: "按关键词/分类/品牌/封装/电气属性搜索已有物料，返回库存三数（现有 stock_qty、已占用 reserved_qty、可用 available_qty）与所属工程。优先用可用量 available_qty 选料。".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "q": { "type": "string", "description": "关键词（匹配规格、MPN、品牌、立创料号、描述）" },
                    "category": { "type": "string", "description": "分类名称或分类 id，例如 电容、电阻" },
                    "manufacturer": { "type": "string", "description": "品牌/厂商，例如 YAGEO、TI" },
                    "package": { "type": "string", "description": "封装，例如 0603" },
                    "attrs": { "type": "object", "description": "属性等值筛选，例如 {\"voltage_rating\":\"16V\"}", "additionalProperties": { "type": "string" } },
                    "in_stock_only": { "type": "boolean", "description": "true = 只返回可用量 > 0 的物料" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "description": "返回条数，默认 20" },
                    "sort": { "type": "string", "enum": ["available", "stock", "updated_at", "value", "usage_count"], "description": "排序字段，默认 available（可用量降序）" }
                }
            }),
            read_only: true,
        },
        McpToolInfo {
            name: "get_part".into(),
            description: "查看单颗物料的完整信息：库存三数、属性、所属工程与位号、数据手册。可按 part_id、立创料号或 MPN 查询。".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "part_id": { "type": "integer", "description": "物料 id（优先）" },
                    "supplier_part": { "type": "string", "description": "立创商城料号" },
                    "mpn": { "type": "string", "description": "厂商型号" }
                }
            }),
            read_only: true,
        },
        McpToolInfo {
            name: "find_alternatives".into(),
            description: "为某颗物料找库存替代料：同规格/同封装/同 MPN 的已有物料，按可用量排序，返回替代理由。缺料时用它避免重复采购。".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "part_id": { "type": "integer", "description": "目标物料 id" },
                    "value": { "type": "string", "description": "目标规格（与 package 搭配）" },
                    "package": { "type": "string", "description": "目标封装" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20, "description": "返回条数，默认 8" }
                }
            }),
            read_only: true,
        },
        McpToolInfo {
            name: "list_projects".into(),
            description: "列出工程（含草稿/待装配/已扣减状态、缺料行数、图片资产数），用于了解已有设计并复用物料。".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "include_drafts": { "type": "boolean", "description": "是否包含草稿工程，默认 true" }
                }
            }),
            read_only: true,
        },
        McpToolInfo {
            name: "get_project_bom".into(),
            description: "查看某个工程的 BOM 明细（每行含物料、位号、用量、库存三数）。可按 project_id 或工程名查询。".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project_id": { "type": "integer", "description": "工程 id" },
                    "project_name": { "type": "string", "description": "工程名称（不区分大小写）" }
                }
            }),
            read_only: true,
        },
        McpToolInfo {
            name: "check_bom".into(),
            description: "校验一份新 BOM 是否可用现有库存满足：逐行匹配已有物料，返回够/缺口/未匹配/可替代料。只读，不写任何数据、不占库存。".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "items": {
                        "type": "array",
                        "description": "BOM 行数组",
                        "items": bom_item_schema()
                    },
                    "allow_alternatives": { "type": "boolean", "description": "缺料时是否返回替代料建议，默认 true" }
                },
                "required": ["items"]
            }),
            read_only: true,
        },
        McpToolInfo {
            name: "save_draft_bom".into(),
            description: "把 AI 给出的新 BOM 保存为草稿工程（status=draft，source_type=mcp）。只匹配已有物料，不创建新物料、不扣库存；未匹配行与缺料会原样返回，由用户在网页端确认后转为正式工程。".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project_name": { "type": "string", "description": "草稿工程名称（不能与已有工程重名）" },
                    "description": { "type": "string", "description": "工程说明" },
                    "note": { "type": "string", "description": "附加备注（追加到说明）" },
                    "items": {
                        "type": "array",
                        "description": "BOM 行数组（只匹配已有物料）",
                        "items": bom_item_schema()
                    }
                },
                "required": ["project_name", "items"]
            }),
            read_only: false,
        },
        McpToolInfo {
            name: "get_guides".into(),
            description: "使用指南：库存口径、推荐工作流（先查库存 → 校验 BOM → 找替代 → 保存草稿）、示例 Prompt。第一次接入建议先调用。".into(),
            input_schema: json!({ "type": "object", "properties": {} }),
            read_only: true,
        },
    ]
}

// ---------------------------------------------------------------------------
// 工具实现
// ---------------------------------------------------------------------------

/// 工具分发入口。
pub async fn call_tool(state: &AppState, name: &str, args: &Value) -> Result<Value, AppError> {
    match name {
        "inventory_overview" => inventory_overview(state, args).await,
        "search_parts" => search_parts(state, args).await,
        "get_part" => get_part(state, args).await,
        "find_alternatives" => find_alternatives(state, args).await,
        "list_projects" => list_projects(state, args).await,
        "get_project_bom" => get_project_bom(state, args).await,
        "check_bom" => check_bom(state, args).await,
        "save_draft_bom" => save_draft_bom(state, args).await,
        "get_guides" => get_guides(state, args).await,
        other => Err(AppError::bad_request(
            "UNKNOWN_TOOL",
            format!("未知工具：{other}"),
        )),
    }
}

async fn inventory_overview(state: &AppState, _args: &Value) -> Result<Value, AppError> {
    let mut conn = state.db.acquire().await?;
    let facets = repo::facets::build_facets(&mut conn).await?;
    let categories: Vec<Value> = facets
        .categories
        .iter()
        .map(|c| json!({ "id": c.id, "name": c.name, "part_count": c.part_count }))
        .collect();

    // 当前缺料/被占满的物料（可用量 <= 0），按可用量升序取前 12 个
    let low_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT p.id FROM parts p \
         WHERE (p.stock_qty - (SELECT COALESCE(SUM(bi.qty), 0) FROM bom_items bi \
             JOIN projects pr ON pr.id = bi.project_id \
             WHERE bi.part_id = p.id AND pr.status = 'active' AND pr.stock_consumed = 0)) <= 0 \
         ORDER BY p.stock_qty ASC, p.id ASC LIMIT 12",
    )
    .fetch_all(&mut *conn)
    .await?;
    let low_parts = repo::parts::load_parts(&mut conn, &low_ids).await?;
    let low_list: Vec<Value> = low_parts
        .iter()
        .map(|p| {
            json!({
                "part_id": p.id,
                "value": p.value,
                "package": p.package,
                "stock_qty": p.stock_qty,
                "reserved_qty": p.reserved_qty,
                "available_qty": p.available_qty,
                "used_by_projects": p.usage.iter().map(|u| u.project_name.clone()).collect::<Vec<_>>(),
            })
        })
        .collect();

    let projects = repo::projects::list_projects(&mut conn).await?;
    let draft_projects: Vec<Value> = projects
        .iter()
        .filter(|p| p.status == "draft")
        .map(|p| json!({ "project_id": p.id, "name": p.name }))
        .collect();
    let active_short: Vec<Value> = projects
        .iter()
        .filter(|p| p.status == "active" && !p.stock_consumed && p.shortage_count > 0)
        .map(|p| {
            json!({
                "project_id": p.id,
                "name": p.name,
                "shortage_count": p.shortage_count,
                "stock_consumed": p.stock_consumed,
            })
        })
        .collect();

    Ok(json!({
        "generated_at": now_iso(),
        "site": facets_stats_site(state),
        "stats": {
            "parts": facets.stats.parts,
            "projects": facets.stats.projects,
            "bom_items": facets.stats.bom_items,
            "used_parts": facets.stats.used_parts,
            "unused_parts": facets.stats.unused_parts,
            "total_stock": facets.stats.total_stock,
            "low_stock_parts": facets.stats.low_stock_parts,
            "draft_projects": facets.stats.draft_projects,
        },
        "categories": categories,
        "low_stock_parts": low_list,
        "draft_projects": draft_projects,
        "active_projects_with_shortage": active_short,
        "stock_semantics": {
            "stock_qty": "现有库存（手头实物数量）",
            "reserved_qty": "已占用：所有正式（active）且未扣减工程的 BOM 用量合计",
            "available_qty": "可用量 = 现有库存 − 已占用，可为负；设计新 BOM 时以它为准",
            "draft": "草稿工程不占用库存",
        },
        "next_steps": [
            "用 search_parts 查可用库存（in_stock_only=true）",
            "用 check_bom 校验新 BOM 是否够用并查看替代料",
            "用 save_draft_bom 把方案保存为草稿工程（不扣库存）"
        ],
    }))
}

fn facets_stats_site(state: &AppState) -> String {
    // 站点名从 settings 读取是异步的；这里只返回服务标识，避免额外查询。
    format!("bomcenter {}", state.cfg.version)
}

async fn search_parts(state: &AppState, args: &Value) -> Result<Value, AppError> {
    let mut conn = state.db.acquire().await?;
    let mut query = PartListQuery::default();
    if let Some(q) = arg_str(args, "q") {
        query.q = Some(q);
    }
    if let Some(cat) = arg_str(args, "category") {
        match cat.parse::<i64>() {
            Ok(id) => query.category_ids.push(id),
            Err(_) => match repo::categories::find_id_by_name(&mut conn, &cat).await? {
                Some(id) => query.category_ids.push(id),
                None => {
                    return Ok(json!({
                        "total": 0,
                        "returned": 0,
                        "items": [],
                        "note": format!("没有名为「{cat}」的分类；可用 inventory_overview 查看全部分类"),
                    }))
                }
            },
        }
    }
    if let Some(m) = arg_str(args, "manufacturer") {
        query.manufacturers.push(m);
    }
    if let Some(p) = arg_str(args, "package") {
        query.packages.push(p);
    }
    if let Some(attrs) = args.get("attrs").and_then(|v| v.as_object()) {
        for (k, v) in attrs {
            let val = match v {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => continue,
            };
            if val.is_empty() {
                continue;
            }
            query.attr_filters.push(format!("{k}:eq:{val}"));
        }
    }
    if arg_bool(args, "in_stock_only", false) {
        query.stock = Some(StockFilter::In);
    }
    let limit = arg_i64(args, "limit").unwrap_or(20).clamp(1, 50);
    query.page = 1;
    query.page_size = limit;
    let sort = arg_str(args, "sort").unwrap_or_else(|| "available".to_string());
    let (sort_key, desc) = match sort.as_str() {
        "available" => (PartSort::Available, true),
        "stock" => (PartSort::Stock, true),
        "updated_at" => (PartSort::UpdatedAt, true),
        "value" => (PartSort::Value, false),
        "usage_count" => (PartSort::UsageCount, true),
        other => {
            return Err(invalid_args(format!(
                "sort 只能是 available / stock / updated_at / value / usage_count，收到：{other}"
            )))
        }
    };
    query.sort = sort_key;
    query.desc = desc;

    let resp = repo::parts::list_parts(&state.db, &query).await?;
    let items: Vec<Value> = resp.items.iter().map(slim_part).collect();
    Ok(json!({
        "total": resp.total,
        "returned": items.len(),
        "page": resp.page,
        "page_size": resp.page_size,
        "items": items,
        "note": "available_qty = 现有库存 − 已占用；优先选择 available_qty 充足的物料",
    }))
}

async fn get_part(state: &AppState, args: &Value) -> Result<Value, AppError> {
    let mut conn = state.db.acquire().await?;
    let part_id = if let Some(id) = arg_i64(args, "part_id") {
        Some(id)
    } else if let Some(sp) = arg_str(args, "supplier_part") {
        find_matching_part(
            &mut conn,
            &MatchQuery {
                supplier_part: Some(&sp),
                mpn: None,
                value: None,
                package: None,
            },
        )
        .await?
        .map(|(id, _)| id)
    } else if let Some(mpn) = arg_str(args, "mpn") {
        find_matching_part(
            &mut conn,
            &MatchQuery {
                supplier_part: None,
                mpn: Some(&mpn),
                value: None,
                package: None,
            },
        )
        .await?
        .map(|(id, _)| id)
    } else {
        return Err(invalid_args(
            "必须提供 part_id、supplier_part 或 mpn 之一",
        ));
    };
    let Some(part_id) = part_id else {
        return Err(AppError::not_found_code(
            "PART_NOT_FOUND",
            "库存中没有找到匹配的物料；可先用 search_parts 搜索",
        ));
    };
    let part = repo::parts::load_part(&mut conn, part_id)
        .await?
        .ok_or_else(|| {
            AppError::not_found_code("PART_NOT_FOUND", format!("物料不存在：{part_id}"))
        })?;
    Ok(json!({
        "found": true,
        "part": full_part(&part),
    }))
}

async fn find_alternatives(state: &AppState, args: &Value) -> Result<Value, AppError> {
    let mut conn = state.db.acquire().await?;
    let limit = arg_i64(args, "limit").unwrap_or(8).clamp(1, 20) as usize;

    let target: Option<Part> = if let Some(id) = arg_i64(args, "part_id") {
        repo::parts::load_part(&mut conn, id).await?
    } else if let Some(value) = arg_str(args, "value") {
        let package = arg_str(args, "package");
        let matched = find_matching_part(
            &mut conn,
            &MatchQuery {
                supplier_part: None,
                mpn: None,
                value: Some(&value),
                package: package.as_deref(),
            },
        )
        .await?;
        match matched {
            Some((id, _)) => repo::parts::load_part(&mut conn, id).await?,
            None => None,
        }
    } else {
        return Err(invalid_args("必须提供 part_id，或 value（可配 package）"));
    };

    let Some(target) = target else {
        return Ok(json!({
            "found": false,
            "alternatives": [],
            "message": "没有找到目标物料；可先用 search_parts 搜索现有库存",
        }));
    };

    let alts = alternatives_for(&mut conn, &target, limit).await?;
    Ok(json!({
        "found": true,
        "target": slim_part(&target),
        "alternatives": alts,
        "note": "替代料按「同规格同封装 → 同规格 → 同 MPN → 同封装」与可用量排序；封装/参数不同者请人工核对后再采用",
    }))
}

async fn list_projects(state: &AppState, args: &Value) -> Result<Value, AppError> {
    let include_drafts = arg_bool(args, "include_drafts", true);
    let mut conn = state.db.acquire().await?;
    let list = repo::projects::list_projects(&mut conn).await?;
    let projects: Vec<Value> = list
        .iter()
        .filter(|p| include_drafts || p.status != "draft")
        .map(summary_value)
        .collect();
    Ok(json!({
        "count": projects.len(),
        "projects": projects,
        "note": "status: active=正式/待装配，draft=草稿；stock_consumed=true 表示已扣减库存（BOM 锁定）；shortage_count 为缺料行数",
    }))
}

async fn get_project_bom(state: &AppState, args: &Value) -> Result<Value, AppError> {
    let mut conn = state.db.acquire().await?;
    let project_id = if let Some(id) = arg_i64(args, "project_id") {
        id
    } else if let Some(name) = arg_str(args, "project_name") {
        repo::projects::find_project_by_name(&mut conn, &name, None)
            .await?
            .ok_or_else(|| {
                AppError::not_found_code(
                    "PROJECT_NOT_FOUND",
                    format!("没有名为「{name}」的工程；可用 list_projects 查看"),
                )
            })?
    } else {
        return Err(invalid_args("必须提供 project_id 或 project_name"));
    };

    let detail = repo::projects::load_project_detail(&mut conn, project_id).await?;
    let items: Vec<Value> = detail
        .items
        .iter()
        .map(|it| {
            let p = &it.part;
            json!({
                "item_id": it.id,
                "part_id": p.id,
                "value": p.value,
                "package": p.package,
                "mpn": p.mpn,
                "manufacturer": p.manufacturer,
                "supplier_part": p.supplier_part,
                "category": p.category_name,
                "designators": it.designators,
                "qty": it.qty,
                "note": it.note,
                "assembly": it.assembly,
                "confirm_status": it.confirm_status,
                "stock_qty": p.stock_qty,
                "reserved_qty": p.reserved_qty,
                "available_qty": p.available_qty,
            })
        })
        .collect();
    Ok(json!({
        "project": summary_value(&detail.project),
        "items": items,
        "assets": detail.assets.iter().map(|a| json!({
            "id": a.id, "kind": a.kind, "name": a.name, "width": a.width, "height": a.height, "byte_size": a.byte_size
        })).collect::<Vec<_>>(),
    }))
}

async fn check_bom(state: &AppState, args: &Value) -> Result<Value, AppError> {
    let allow_alternatives = arg_bool(args, "allow_alternatives", true);
    let items = parse_bom_items(args)?;
    let mut conn = state.db.acquire().await?;

    // 1) 逐行匹配已有物料
    let mut resolved: Vec<(BomLineInput, Option<(i64, &'static str)>)> = Vec::new();
    for it in &items {
        let matched = find_matching_part(
            &mut conn,
            &MatchQuery {
                supplier_part: it.supplier_part.as_deref(),
                mpn: it.mpn.as_deref(),
                value: it.value.as_deref(),
                package: it.package.as_deref(),
            },
        )
        .await?;
        resolved.push((it.clone(), matched));
    }

    // 2) 批量加载匹配到的物料
    let mut ids: Vec<i64> = resolved.iter().filter_map(|(_, m)| m.map(|(id, _)| id)).collect();
    ids.sort_unstable();
    ids.dedup();
    let parts = repo::parts::load_parts(&mut conn, &ids).await?;
    let part_map: HashMap<i64, Part> = parts.into_iter().map(|p| (p.id, p)).collect();
    let mut remaining: HashMap<i64, i64> =
        part_map.iter().map(|(id, p)| (*id, p.available_qty)).collect();

    // 3) 逐行判断（同一物料多次出现时按顺序消耗剩余可用量）
    let mut lines: Vec<Value> = Vec::with_capacity(resolved.len());
    let mut total_qty: i64 = 0;
    let mut shortage_qty: i64 = 0;
    let mut enough_lines: i64 = 0;
    let mut shortage_lines: i64 = 0;
    let mut unmatched_lines: i64 = 0;
    for (it, matched) in &resolved {
        total_qty += it.qty;
        match matched {
            Some((pid, matched_by)) => {
                let Some(p) = part_map.get(pid) else {
                    unmatched_lines += 1;
                    lines.push(json!({
                        "input": it.to_json(),
                        "status": "unmatched",
                        "message": "匹配到的物料已不存在，请重新查询",
                    }));
                    continue;
                };
                let avail_before = *remaining.get(pid).unwrap_or(&0);
                let short = (it.qty - avail_before).max(0);
                let avail_after = avail_before - it.qty;
                remaining.insert(*pid, avail_after);
                if short > 0 {
                    shortage_lines += 1;
                    shortage_qty += short;
                } else {
                    enough_lines += 1;
                }
                let mut line = json!({
                    "input": it.to_json(),
                    "status": if short > 0 { "shortage" } else { "enough" },
                    "matched_by": matched_by,
                    "part": slim_part(p),
                    "available_before": avail_before,
                    "available_after": avail_after,
                    "shortage_qty": short,
                });
                if short > 0 && allow_alternatives {
                    let alts = alternatives_for(&mut conn, p, 5).await?;
                    line["alternatives"] = Value::Array(alts);
                }
                lines.push(line);
            }
            None => {
                unmatched_lines += 1;
                let similar =
                    similar_for_unmatched(&mut conn, it.value.as_deref(), it.mpn.as_deref(), 5)
                        .await?;
                lines.push(json!({
                    "input": it.to_json(),
                    "status": "unmatched",
                    "message": "库存中没有匹配的物料（save_draft_bom 不会创建新物料，此行为未匹配）",
                    "similar_in_stock": similar,
                }));
            }
        }
    }

    Ok(json!({
        "summary": {
            "total_lines": lines.len(),
            "enough_lines": enough_lines,
            "shortage_lines": shortage_lines,
            "unmatched_lines": unmatched_lines,
            "total_qty": total_qty,
            "shortage_qty": shortage_qty,
        },
        "lines": lines,
        "notes": [
            "库存按 available_qty（现有 − 已占用）判断；check_bom 只读，不占用也不扣减库存。",
            "shortage 行可用 alternatives 中的替代料；unmatched 行说明库里没有该物料，需要采购或在网页端新建。"
        ],
    }))
}

async fn save_draft_bom(state: &AppState, args: &Value) -> Result<Value, AppError> {
    let raw_name = arg_str(args, "project_name")
        .ok_or_else(|| invalid_args("project_name 不能为空"))?;
    let name = repo::projects::validate_project_name(&raw_name)?;
    let items = parse_bom_items(args)?;
    let description = arg_str(args, "description").unwrap_or_default();
    let note = arg_str(args, "note").unwrap_or_default();
    let full_description = match (description.is_empty(), note.is_empty()) {
        (true, true) => String::new(),
        (false, true) => description,
        (true, false) => note,
        (false, false) => format!("{description}\n\n{note}"),
    };

    let mut tx = state.db.begin().await?;
    if let Some(existing) = repo::projects::find_project_by_name(&mut tx, &name, None).await? {
        return Err(AppError::conflict(
            "PROJECT_NAME_EXISTS",
            format!("已存在同名工程：{name}（id={existing}）；请换一个名称"),
        ));
    }

    // 逐行匹配已有物料（不创建物料）
    let mut resolved: Vec<(BomLineInput, Option<i64>)> = Vec::new();
    for it in &items {
        let matched = find_matching_part(
            &mut tx,
            &MatchQuery {
                supplier_part: it.supplier_part.as_deref(),
                mpn: it.mpn.as_deref(),
                value: it.value.as_deref(),
                package: it.package.as_deref(),
            },
        )
        .await?;
        resolved.push((it.clone(), matched.map(|(id, _)| id)));
    }

    let now = now_iso();
    let res = sqlx::query(
        "INSERT INTO projects (name, description, source_type, source_file, status, created_at, updated_at) \
         VALUES (?, ?, 'mcp', '', 'draft', ?, ?)",
    )
    .bind(&name)
    .bind(&full_description)
    .bind(&now)
    .bind(&now)
    .execute(&mut *tx)
    .await;
    let res = match res {
        Ok(r) => r,
        Err(err) if repo::is_unique_violation(&err) => {
            return Err(AppError::conflict(
                "PROJECT_NAME_EXISTS",
                format!("已存在同名工程：{name}；请换一个名称"),
            ))
        }
        Err(err) => return Err(AppError::from(err)),
    };
    let project_id = res.last_insert_rowid();

    let mut lines_created: i64 = 0;
    let mut lines_merged: i64 = 0;
    let mut matched_lines: i64 = 0;
    let mut unmatched: Vec<Value> = Vec::new();
    let mut needed: HashMap<i64, i64> = HashMap::new();
    for (it, pid) in &resolved {
        match pid {
            Some(pid) => {
                matched_lines += 1;
                let (_, merged) = repo::items::add_or_merge_item(
                    &mut tx,
                    project_id,
                    *pid,
                    it.designators.as_deref().unwrap_or(""),
                    it.qty,
                    it.note.as_deref().unwrap_or(""),
                    "",
                    "",
                )
                .await?;
                if merged {
                    lines_merged += 1;
                } else {
                    lines_created += 1;
                }
                *needed.entry(*pid).or_insert(0) += it.qty;
            }
            None => {
                let mut v = it.to_json();
                if let Some(obj) = v.as_object_mut() {
                    obj.insert(
                        "message".into(),
                        json!("库存中没有匹配的物料；草稿未写入该行，请采购或在网页端新建物料后再补行"),
                    );
                }
                unmatched.push(v);
            }
        }
    }
    repo::projects::touch_project(&mut tx, project_id).await?;
    tx.commit().await?;

    // 缺料分析（草稿不占库存：可用量 = 现有 − 其他正式工程的占用）
    let mut conn = state.db.acquire().await?;
    let mut part_ids: Vec<i64> = needed.keys().copied().collect();
    part_ids.sort_unstable();
    let parts = repo::parts::load_parts(&mut conn, &part_ids).await?;
    let mut shortages: Vec<Value> = Vec::new();
    let mut shortage_qty: i64 = 0;
    for p in &parts {
        let req = needed.get(&p.id).copied().unwrap_or(0);
        let avail = p.available_qty;
        if req > avail {
            let short = req - avail;
            shortage_qty += short;
            shortages.push(json!({
                "part_id": p.id,
                "value": p.value,
                "package": p.package,
                "required": req,
                "available_qty": avail,
                "shortage": short,
            }));
        }
    }

    Ok(json!({
        "project_id": project_id,
        "project_name": name,
        "status": "draft",
        "lines_created": lines_created,
        "lines_merged": lines_merged,
        "matched_lines": matched_lines,
        "unmatched_lines": unmatched,
        "shortages": shortages,
        "shortage_qty": shortage_qty,
        "message": "已保存为草稿工程（不占用库存、未扣减库存）。请在网页端「工程 BOM」确认后转为正式工程，正式工程会占用库存并在装配时扣减。",
        "next_steps": [
            "打开网页端「工程 BOM」查看草稿工程",
            "补齐未匹配的物料后点击「转为正式」",
            "装配时在工程详情点击「装配扣减库存」"
        ],
    }))
}

async fn get_guides(state: &AppState, _args: &Value) -> Result<Value, AppError> {
    Ok(json!({
        "server": {
            "name": crate::mcp::SERVER_NAME,
            "version": state.cfg.version,
            "protocol_version": crate::mcp::PROTOCOL_VERSION,
            "endpoint": "/mcp",
            "auth": "请求头 Authorization: Bearer <token> 或 X-API-Key: <token>",
        },
        "stock_semantics": {
            "stock_qty": "现有库存（手头实物数量）",
            "reserved_qty": "已占用：所有正式（active）且未扣减工程的 BOM 用量合计",
            "available_qty": "可用量 = 现有库存 − 已占用（可为负）；判断够不够以它为准",
            "draft": "草稿工程不占用库存；正式工程占用库存；装配扣减后从现有库存扣除并生成可撤销流水",
        },
        "workflow": [
            "1. inventory_overview：先看家底（总库存、缺料物料、草稿/正式工程）",
            "2. search_parts（in_stock_only=true 或 sort=available）：为每个功能块挑选 available_qty 充足的已有物料",
            "3. check_bom：把拟定的新 BOM 传入，得到 enough / shortage / unmatched 与替代料建议",
            "4. find_alternatives：对 shortage 行找同规格同封装且库存充足的替代料，避免重复采购",
            "5. save_draft_bom：把最终方案保存为草稿工程（不扣库存、不创建新物料），由用户在网页端确认转正式",
            "6. 若库中确实没有某物料：在结果里明确告知需要采购，并给出参数建议（值/封装/耐压/精度等）"
        ],
        "rules": [
            "优先使用 available_qty 充足的物料；同规格同封装优先，其次同规格不同封装（提示用户核对焊盘）",
            "不要编造 part_id、库存数量或物料参数；所有库存与属性以工具返回为准",
            "save_draft_bom 只匹配已有物料：未匹配行会原样返回，不会创建新物料，也不会扣库存",
            "草稿工程重名会被拒绝；命名建议带上日期或版本，例如「XXX 主板 RevA 2026-12」"
        ],
        "prompt_example": "你是我的硬件设计助手。请先调用 bomcenter MCP 的 inventory_overview 了解库存，再用 search_parts 查找可用物料；设计新电路时优先选用 available_qty 充足的已有元器件，避免重复购买；把新 BOM 用 check_bom 校验，缺料时用 find_alternatives 找库存替代料；最后用 save_draft_bom 保存为草稿工程，并列出需要采购的物料清单。",
        "tool_summary": [
            { "name": "inventory_overview", "purpose": "库存总览与缺料清单" },
            { "name": "search_parts", "purpose": "搜索已有物料（含库存三数、所属工程）" },
            { "name": "get_part", "purpose": "查看单颗物料完整信息" },
            { "name": "find_alternatives", "purpose": "找库存替代料" },
            { "name": "list_projects", "purpose": "列出工程与状态" },
            { "name": "get_project_bom", "purpose": "查看工程 BOM 明细" },
            { "name": "check_bom", "purpose": "校验新 BOM 够不够（只读）" },
            { "name": "save_draft_bom", "purpose": "保存草稿工程（不扣库存、不建物料）" },
            { "name": "get_guides", "purpose": "本指南" }
        ],
    }))
}

/// 供 `inventory_overview` 等复用的占位（避免未使用导入告警）。
#[allow(dead_code)]
async fn _pool_hint(_pool: &SqlitePool) {}
