//! 物料（parts）的数据库访问：读取装配、分页筛选、去重创建/复用、PATCH、删除。

use crate::api_types::{AttributeValue, Part, PartInput, PartListResponse, PartSaveResponse, Usage};
use crate::domain::dedupe::{dedupe_key, normalize_supplier_part};
use crate::domain::designator::parse_designators;
use crate::domain::value::parse_for_unit;
use crate::error::AppError;
use crate::repo::attributes::{AttributeDefRow, ResolvedAttr};
use crate::repo::is_unique_violation;
use crate::repo::query::parse_path_id;
use crate::util::now_iso;
use serde_json::json;
use sqlx::query_builder::QueryBuilder;
use sqlx::{FromRow, Postgres, PgConnection, PgPool};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

/// parts 表的完整行（不含装配字段）。
#[derive(Debug, Clone, FromRow)]
pub struct PartCore {
    pub id: i64,
    pub dedupe_key: String,
    pub category_id: i64,
    pub value: String,
    pub package: String,
    pub mpn: String,
    pub manufacturer: String,
    pub supplier: String,
    pub supplier_part: String,
    pub description: String,
    pub datasheet_url: String,
    pub stock_qty: i64,
    pub in_library: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, FromRow)]
struct PartListRow {
    id: i64,
    category_id: i64,
    category_name: String,
    value: String,
    package: String,
    mpn: String,
    manufacturer: String,
    supplier: String,
    supplier_part: String,
    description: String,
    datasheet_url: String,
    stock_qty: i64,
    in_library: i64,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, FromRow)]
struct PartAttrRow {
    part_id: i64,
    attribute_id: i64,
    key: String,
    label: String,
    unit: String,
    data_type: String,
    value_text: String,
    value_num: Option<f64>,
}

#[derive(Debug, FromRow)]
struct PartUsageRow {
    part_id: i64,
    project_id: i64,
    project_name: String,
    qty: i64,
    designators: String,
    project_status: String,
    stock_consumed: i64,
}

struct UsageAcc {
    project_name: String,
    qty: i64,
    designators: Vec<String>,
    project_status: String,
    consumed: bool,
}

/// 已占用量的 SQL 子查询（依赖外层别名 `p`）：所有 active 且未扣减工程的本物料 BOM 用量合计。
const RESERVED_SQL: &str = "(SELECT COALESCE(SUM(bi_r.qty)::bigint, 0) FROM bom_items bi_r \
     JOIN projects pr_r ON pr_r.id = bi_r.project_id \
     WHERE bi_r.part_id = p.id AND pr_r.status = 'active' AND pr_r.stock_consumed = 0)";

/// 可用量表达式：现有库存 − 已占用量（可为负）。
const AVAILABLE_SQL: &str = "(p.stock_qty - (SELECT COALESCE(SUM(bi_a.qty)::bigint, 0) FROM bom_items bi_a \
     JOIN projects pr_a ON pr_a.id = bi_a.project_id \
     WHERE bi_a.part_id = p.id AND pr_a.status = 'active' AND pr_a.stock_consumed = 0))";

fn trim_to_string(v: Option<&str>) -> String {
    v.map(str::trim).unwrap_or("").to_string()
}

fn empty_part_error() -> AppError {
    AppError::bad_request(
        "EMPTY_PART",
        "物料至少需要填写数值/型号、厂家型号或立创料号之一",
    )
}

fn duplicate_part_error(existing_id: i64) -> AppError {
    AppError::conflict("PART_DUPLICATE", "已存在相同去重键的物料")
        .with_details(json!({ "existing_id": existing_id }))
}

/// 读取单个物料的原始行（不含分类名/属性/使用情况）。
pub async fn load_part_core(
    conn: &mut PgConnection,
    id: i64,
) -> Result<Option<PartCore>, AppError> {
    let row: Option<PartCore> = sqlx::query_as(
        "SELECT id, dedupe_key, category_id, value, package, mpn, manufacturer, supplier, \
         supplier_part, description, datasheet_url, stock_qty, in_library, created_at, updated_at \
         FROM parts WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row)
}

/// 批量装配完整 Part（基础字段 + 分类名 + 属性 + 使用情况），按传入的 ids 顺序返回。
///
/// 属性按 (sort_order, attribute_id) 排序；usage 每个工程一行（qty 求和、位号合并去重自然排序）。
pub async fn load_parts(
    conn: &mut PgConnection,
    ids: &[i64],
) -> Result<Vec<Part>, AppError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    // 去重但保留顺序
    let mut unique_ids: Vec<i64> = Vec::with_capacity(ids.len());
    let mut seen: HashSet<i64> = HashSet::new();
    for id in ids {
        if seen.insert(*id) {
            unique_ids.push(*id);
        }
    }

    // 1) 基础行 + 分类名
    let mut qb = QueryBuilder::<Postgres>::new(
        "SELECT p.id, p.category_id, c.name AS category_name, p.value, p.package, p.mpn, \
         p.manufacturer, p.supplier, p.supplier_part, p.description, p.datasheet_url, \
         p.stock_qty, p.in_library, p.created_at, p.updated_at \
         FROM parts p JOIN categories c ON c.id = p.category_id WHERE p.id IN (",
    );
    for (i, id) in unique_ids.iter().enumerate() {
        if i > 0 {
            qb.push(", ");
        }
        qb.push_bind(*id);
    }
    qb.push(")");
    let base_rows: Vec<PartListRow> = qb.build_query_as().fetch_all(&mut *conn).await?;

    // 2) 属性（一次批量查询，避免 N+1）
    let mut qb = QueryBuilder::<Postgres>::new(
        "SELECT pa.part_id, pa.attribute_id, d.key, d.label, d.unit, d.data_type, \
         pa.value_text, pa.value_num \
         FROM part_attributes pa JOIN attribute_defs d ON d.id = pa.attribute_id \
         WHERE pa.part_id IN (",
    );
    for (i, id) in unique_ids.iter().enumerate() {
        if i > 0 {
            qb.push(", ");
        }
        qb.push_bind(*id);
    }
    qb.push(") ORDER BY d.sort_order ASC, d.id ASC");
    let attr_rows: Vec<PartAttrRow> = qb.build_query_as().fetch_all(&mut *conn).await?;
    let mut attr_map: HashMap<i64, Vec<AttributeValue>> = HashMap::new();
    for r in attr_rows {
        attr_map.entry(r.part_id).or_default().push(AttributeValue {
            attribute_id: r.attribute_id,
            key: r.key,
            label: r.label,
            unit: r.unit,
            data_type: r.data_type,
            value_text: r.value_text,
            value_num: r.value_num,
        });
    }

    // 3) 使用情况（一次批量查询，在内存里按工程聚合）
    let mut qb = QueryBuilder::<Postgres>::new(
        "SELECT bi.part_id, bi.project_id, pr.name AS project_name, bi.qty, bi.designators, \
         pr.status AS project_status, pr.stock_consumed AS stock_consumed \
         FROM bom_items bi JOIN projects pr ON pr.id = bi.project_id \
         WHERE bi.part_id IN (",
    );
    for (i, id) in unique_ids.iter().enumerate() {
        if i > 0 {
            qb.push(", ");
        }
        qb.push_bind(*id);
    }
    qb.push(") ORDER BY bi.project_id ASC, bi.id ASC");
    let usage_rows: Vec<PartUsageRow> = qb.build_query_as().fetch_all(&mut *conn).await?;
    let mut usage_map: HashMap<i64, BTreeMap<i64, UsageAcc>> = HashMap::new();
    for r in usage_rows {
        let acc = usage_map
            .entry(r.part_id)
            .or_default()
            .entry(r.project_id)
            .or_insert_with(|| UsageAcc {
                project_name: r.project_name.clone(),
                qty: 0,
                designators: Vec::new(),
                project_status: r.project_status.clone(),
                consumed: r.stock_consumed != 0,
            });
        acc.qty += r.qty;
        acc.designators.extend(parse_designators(&r.designators));
    }

    // 3.5) 已占用量（一次批量聚合：active 且未扣减工程的 BOM 用量合计）
    let mut qb = QueryBuilder::<Postgres>::new(
        "SELECT bi.part_id AS part_id, COALESCE(SUM(bi.qty)::bigint, 0) AS qty \
         FROM bom_items bi JOIN projects pr ON pr.id = bi.project_id \
         WHERE pr.status = 'active' AND pr.stock_consumed = 0 AND bi.part_id IN (",
    );
    for (i, id) in unique_ids.iter().enumerate() {
        if i > 0 {
            qb.push(", ");
        }
        qb.push_bind(*id);
    }
    qb.push(") GROUP BY bi.part_id");
    let reserved_rows: Vec<(i64, i64)> = qb.build_query_as().fetch_all(&mut *conn).await?;
    let reserved_map: HashMap<i64, i64> = reserved_rows.into_iter().collect();

    // 4) 组装，按传入顺序输出
    let mut parts: HashMap<i64, Part> = HashMap::new();
    for row in base_rows {
        let id = row.id;
        let attributes = attr_map.remove(&id).unwrap_or_default();
        let usage = usage_map
            .remove(&id)
            .map(|acc| {
                acc.into_iter()
                    .map(|(project_id, mut a)| {
                        a.designators.sort_by(|x, y| natural_cmp(x, y));
                        a.designators.dedup();
                        Usage {
                            project_id,
                            project_name: a.project_name,
                            qty: a.qty,
                            designators: a.designators.join(","),
                            project_status: a.project_status,
                            consumed: a.consumed,
                        }
                    })
                    .collect::<Vec<Usage>>()
            })
            .unwrap_or_default();
        let reserved_qty = reserved_map.get(&id).copied().unwrap_or(0);
        parts.insert(
            id,
            Part {
                id,
                category_id: row.category_id,
                category_name: row.category_name,
                value: row.value,
                package: row.package,
                mpn: row.mpn,
                manufacturer: row.manufacturer,
                supplier: row.supplier,
                supplier_part: row.supplier_part,
                description: row.description,
                datasheet_url: row.datasheet_url,
                stock_qty: row.stock_qty,
                reserved_qty,
                available_qty: row.stock_qty - reserved_qty,
                in_library: row.in_library != 0,
                attributes,
                usage,
                created_at: row.created_at,
                updated_at: row.updated_at,
            },
        );
    }
    Ok(unique_ids
        .into_iter()
        .filter_map(|id| parts.remove(&id))
        .collect())
}

/// 读取单个完整 Part。
pub async fn load_part(conn: &mut PgConnection, id: i64) -> Result<Option<Part>, AppError> {
    let mut parts = load_parts(conn, &[id]).await?;
    Ok(parts.pop())
}

/// 位号自然排序（复用 domain 规则）。
fn natural_cmp(a: &str, b: &str) -> Ordering {
    crate::domain::designator::natural_cmp(a, b)
}

// ---------------------------------------------------------------------------
// 列表筛选
// ---------------------------------------------------------------------------

/// 排序字段白名单。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartSort {
    Relevance,
    UpdatedAt,
    Value,
    Category,
    Manufacturer,
    SupplierPart,
    UsageCount,
    /// 可用量（现有库存 − 已占用），可为负。
    Available,
    /// 现有库存。
    Stock,
    /// 已占用量（所有 active 且未扣减工程的 BOM 用量合计）。
    Reserved,
}

/// 库存状态筛选（GET /api/parts?stock=...）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StockFilter {
    /// 可用量 > 0（有可用库存）。
    In,
    /// 可用量 <= 0 且现有库存 > 0（库存被占满/超占，需要补货）。
    Low,
    /// 现有库存 = 0（缺货）。
    Out,
    /// 可用量 < 0（已被工程占用超过现有库存，即超占用）。
    Over,
}

/// GET /api/parts 的查询条件（由路由层解析查询串后传入）。
#[derive(Debug, Clone)]
pub struct PartListQuery {
    pub q: Option<String>,
    pub category_ids: Vec<i64>,
    pub manufacturers: Vec<String>,
    pub packages: Vec<String>,
    pub project_id: Option<i64>,
    /// 库存状态筛选。
    pub stock: Option<StockFilter>,
    /// 只返回未被任何工程使用的物料（与 used_only 互斥，优先本项）。
    pub unused_only: bool,
    /// 只返回被工程使用的物料。
    pub used_only: bool,
    /// 原始属性筛选表达式 `key:op:value`。
    pub attr_filters: Vec<String>,
    pub sort: PartSort,
    /// true = DESC，false = ASC。
    pub desc: bool,
    pub page: i64,
    pub page_size: i64,
    /// 为 true 时不隐藏“可用量 <= 0”的物料（供管理/MCP 查看完整库）。
    pub include_unavailable: bool,
}

impl Default for PartListQuery {
    fn default() -> Self {
        Self {
            q: None,
            category_ids: Vec::new(),
            manufacturers: Vec::new(),
            packages: Vec::new(),
            project_id: None,
            stock: None,
            unused_only: false,
            used_only: false,
            attr_filters: Vec::new(),
            sort: PartSort::UpdatedAt,
            desc: true,
            page: 1,
            page_size: 50,
            include_unavailable: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttrOp {
    Eq,
    Ne,
    Contains,
    Gte,
    Lte,
    In,
    Exists,
}

struct ResolvedAttrFilter {
    def: AttributeDefRow,
    op: AttrOp,
    value: String,
}

/// 解析 `key:op:value` 并查找属性定义；未知 key → 400 `UNKNOWN_ATTRIBUTE`。
async fn resolve_attr_filters(
    conn: &mut PgConnection,
    raw_filters: &[String],
) -> Result<Vec<ResolvedAttrFilter>, AppError> {
    let mut out = Vec::with_capacity(raw_filters.len());
    for raw in raw_filters {
        let mut it = raw.splitn(3, ':');
        let key = it.next().unwrap_or("").trim();
        let op_raw = it.next().unwrap_or("").trim();
        let Some(value) = it.next() else {
            return Err(AppError::bad_request(
                "INVALID_ATTR_FILTER",
                format!("属性筛选格式应为 key:op:value：{raw}"),
            ));
        };
        if key.is_empty() || op_raw.is_empty() {
            return Err(AppError::bad_request(
                "INVALID_ATTR_FILTER",
                format!("属性筛选格式应为 key:op:value：{raw}"),
            ));
        }
        let op = match op_raw.to_ascii_lowercase().as_str() {
            "eq" => AttrOp::Eq,
            "ne" => AttrOp::Ne,
            "contains" => AttrOp::Contains,
            "gte" => AttrOp::Gte,
            "lte" => AttrOp::Lte,
            "in" => AttrOp::In,
            "exists" => AttrOp::Exists,
            other => {
                return Err(AppError::bad_request(
                    "INVALID_ATTR_FILTER",
                    format!("不支持的属性筛选操作符：{other}"),
                ))
            }
        };
        let df = crate::repo::attributes::find_def_by_key(conn, key)
            .await?
            .ok_or_else(|| {
                AppError::bad_request("UNKNOWN_ATTRIBUTE", format!("未知的属性：{key}"))
                    .with_details(json!({ "key": key }))
            })?;
        if let AttrOp::Exists = op {
            let lower = value.trim().to_ascii_lowercase();
            if !matches!(
                lower.as_str(),
                "true" | "false" | "1" | "0" | "yes" | "no"
            ) {
                return Err(AppError::bad_request(
                    "INVALID_ATTR_FILTER",
                    format!("exists 的取值必须为 true 或 false：{value}"),
                ));
            }
        }
        out.push(ResolvedAttrFilter {
            def: df,
            op,
            value: value.trim().to_string(),
        });
    }
    Ok(out)
}

/// 把单个属性筛选条件追加到 WHERE 子句（调用方负责前置 AND）。
///
/// 数值属性（data_type='number'）优先比较 part_attributes.value_num：
/// 过滤值用 `parse_for_unit(value, def.unit)` 解析；解析失败回退文本比较。
/// `ne` 与等值相反：不存在该属性或属性值不等于过滤值时均匹配。
fn push_attr_filter(qb: &mut QueryBuilder<'_, Postgres>, f: &ResolvedAttrFilter) {
    let id = f.def.id;
    let numeric = f.def.data_type == "number";
    match f.op {
        AttrOp::Exists => {
            let present = matches!(
                f.value.to_ascii_lowercase().as_str(),
                "true" | "1" | "yes"
            );
            if present {
                qb.push("EXISTS (");
            } else {
                qb.push("NOT EXISTS (");
            }
            qb.push(
                "SELECT 1 FROM part_attributes pa WHERE pa.part_id = p.id AND pa.attribute_id = ",
            )
            .push_bind(id)
            .push(")");
        }
        AttrOp::Eq | AttrOp::Ne => {
            let fnum = if numeric {
                parse_for_unit(&f.value, &f.def.unit)
            } else {
                None
            };
            if matches!(f.op, AttrOp::Ne) {
                qb.push("NOT EXISTS (");
            } else {
                qb.push("EXISTS (");
            }
            qb.push(
                "SELECT 1 FROM part_attributes pa WHERE pa.part_id = p.id AND pa.attribute_id = ",
            )
            .push_bind(id)
            .push(" AND ");
            match fnum {
                Some(n) => {
                    qb.push("(pa.value_num = ")
                        .push_bind(n)
                        .push(" OR (pa.value_num IS NULL AND lower(pa.value_text) = lower(")
                        .push_bind(f.value.clone())
                        .push(")))");
                }
                None => {
                    qb.push("lower(pa.value_text) = lower(")
                        .push_bind(f.value.clone())
                        .push(")");
                }
            }
            qb.push(")");
        }
        AttrOp::Contains => {
            qb.push(
                "EXISTS (SELECT 1 FROM part_attributes pa WHERE pa.part_id = p.id AND pa.attribute_id = ",
            )
            .push_bind(id)
            .push(" AND strpos(lower(pa.value_text), lower(")
            .push_bind(f.value.clone())
            .push(")) > 0)");
        }
        AttrOp::Gte | AttrOp::Lte => {
            let op_sql = if matches!(f.op, AttrOp::Gte) {
                ">="
            } else {
                "<="
            };
            let fnum = if numeric {
                parse_for_unit(&f.value, &f.def.unit)
            } else {
                None
            };
            qb.push(
                "EXISTS (SELECT 1 FROM part_attributes pa WHERE pa.part_id = p.id AND pa.attribute_id = ",
            )
            .push_bind(id)
            .push(" AND ");
            match fnum {
                Some(n) => {
                    qb.push("pa.value_num IS NOT NULL AND pa.value_num ")
                        .push(op_sql)
                        .push(" ")
                        .push_bind(n);
                }
                None => {
                    qb.push("lower(pa.value_text) ")
                        .push(op_sql)
                        .push(" lower(")
                        .push_bind(f.value.clone())
                        .push(")");
                }
            }
            qb.push(")");
        }
        AttrOp::In => {
            let tokens: Vec<&str> = f
                .value
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if tokens.is_empty() {
                qb.push("0 = 1");
                return;
            }
            qb.push(
                "EXISTS (SELECT 1 FROM part_attributes pa WHERE pa.part_id = p.id AND pa.attribute_id = ",
            )
            .push_bind(id)
            .push(" AND (");
            for (i, tok) in tokens.iter().enumerate() {
                if i > 0 {
                    qb.push(" OR ");
                }
                let fnum = if numeric {
                    parse_for_unit(tok, &f.def.unit)
                } else {
                    None
                };
                match fnum {
                    Some(n) => {
                        qb.push("(pa.value_num = ")
                            .push_bind(n)
                            .push(" OR (pa.value_num IS NULL AND lower(pa.value_text) = lower(")
                            .push_bind((*tok).to_string())
                            .push(")))");
                    }
                    None => {
                        qb.push("lower(pa.value_text) = lower(")
                            .push_bind((*tok).to_string())
                            .push(")");
                    }
                }
            }
            qb.push("))");
        }
    }
}

/// 追加 FROM 之后的全部 WHERE 条件（同键 OR、跨键 AND、属性条件之间 AND）。
fn push_part_filters(
    qb: &mut QueryBuilder<'_, Postgres>,
    q: &PartListQuery,
    attrs: &[ResolvedAttrFilter],
) {
    let mut started = false;
    macro_rules! next_cond {
        () => {
            if started {
                qb.push(" AND ");
            } else {
                qb.push(" WHERE ");
                started = true;
            }
        };
    }

    // 物料库只显示已入库（in_library=1）的物料；工程导入生成但尚未入库的物料不显示。
    next_cond!();
    qb.push("p.in_library = 1");

    // 默认隐藏可用量为 0（或负数）的物料；显式库存筛选（low/out/over）或
    // include_unavailable=true 时放开。
    if q.stock.is_none() && !q.include_unavailable {
        next_cond!();
        qb.push(AVAILABLE_SQL).push(" > 0");
    }

    if !q.category_ids.is_empty() {
        next_cond!();
        qb.push("p.category_id IN (");
        for (i, id) in q.category_ids.iter().enumerate() {
            if i > 0 {
                qb.push(", ");
            }
            qb.push_bind(*id);
        }
        qb.push(")");
    }

    if !q.manufacturers.is_empty() {
        next_cond!();
        qb.push("p.manufacturer IN (");
        for (i, m) in q.manufacturers.iter().enumerate() {
            if i > 0 {
                qb.push(", ");
            }
            qb.push_bind(m.clone());
        }
        qb.push(")");
    }

    if !q.packages.is_empty() {
        next_cond!();
        qb.push("p.package IN (");
        for (i, p) in q.packages.iter().enumerate() {
            if i > 0 {
                qb.push(", ");
            }
            qb.push_bind(p.clone());
        }
        qb.push(")");
    }

    if let Some(project_id) = q.project_id {
        next_cond!();
        qb.push("EXISTS (SELECT 1 FROM library_projects bi WHERE bi.part_id = p.id AND bi.project_id = ")
            .push_bind(project_id)
            .push(")");
    }

    if let Some(stock) = q.stock {
        next_cond!();
        match stock {
            StockFilter::In => {
                qb.push(AVAILABLE_SQL).push(" > 0");
            }
            StockFilter::Low => {
                qb.push(AVAILABLE_SQL).push(" <= 0 AND p.stock_qty > 0");
            }
            StockFilter::Out => {
                qb.push("p.stock_qty = 0");
            }
            StockFilter::Over => {
                qb.push(AVAILABLE_SQL).push(" < 0");
            }
        }
    }

    if q.unused_only {
        next_cond!();
        qb.push("NOT EXISTS (SELECT 1 FROM bom_items bi WHERE bi.part_id = p.id)");
    } else if q.used_only {
        next_cond!();
        qb.push("EXISTS (SELECT 1 FROM bom_items bi WHERE bi.part_id = p.id)");
    }

    for f in attrs {
        next_cond!();
        push_attr_filter(qb, f);
    }
}

/// 追加 ORDER BY 子句（方向只来自布尔值，排序键来自白名单枚举）。
fn push_order(qb: &mut QueryBuilder<'_, Postgres>, sort: PartSort, desc: bool) {
    let dir = if desc { "DESC" } else { "ASC" };
    match sort {
        PartSort::Relevance | PartSort::UpdatedAt => {
            qb.push("p.updated_at ").push(dir).push(", p.id ").push(dir);
        }
        PartSort::Value => {
            qb.push("lower(p.value) ")
                .push(dir)
                .push(", p.id ")
                .push(dir);
        }
        PartSort::Category => {
            qb.push("c.sort_order ")
                .push(dir)
                .push(", lower(c.name) ")
                .push(dir)
                .push(", p.id ")
                .push(dir);
        }
        PartSort::Manufacturer => {
            qb.push("lower(p.manufacturer) ")
                .push(dir)
                .push(", p.id ")
                .push(dir);
        }
        PartSort::SupplierPart => {
            qb.push("lower(p.supplier_part) ")
                .push(dir)
                .push(", p.id ")
                .push(dir);
        }
        PartSort::UsageCount => {
            qb.push(
                "(SELECT COUNT(DISTINCT bi.project_id) FROM bom_items bi WHERE bi.part_id = p.id) ",
            )
            .push(dir)
            .push(", p.id ")
            .push(dir);
        }
        PartSort::Available => {
            qb.push(AVAILABLE_SQL)
                .push(" ")
                .push(dir)
                .push(", p.id ")
                .push(dir);
        }
        PartSort::Stock => {
            qb.push("p.stock_qty ")
                .push(dir)
                .push(", p.id ")
                .push(dir);
        }
        PartSort::Reserved => {
            qb.push(RESERVED_SQL)
                .push(" ")
                .push(dir)
                .push(", p.id ")
                .push(dir);
        }
    }
}

/// GET /api/parts 主查询：过滤、排序、分页，再批量装配属性与使用情况。
pub async fn list_parts(
    pool: &PgPool,
    query: &PartListQuery,
) -> Result<PartListResponse, AppError> {
    let mut conn = pool.acquire().await?;
    let attrs = resolve_attr_filters(&mut conn, &query.attr_filters).await?;

    let mut terms: Vec<_> = query.q.as_deref().unwrap_or_default().split_whitespace()
        .map(|s| s.to_lowercase().replace(['µ', 'μ'], "u")).collect();
    terms.sort();
    terms.dedup();
    if terms.len() > 16 || terms.iter().map(String::len).sum::<usize>() > 1024 {
        return Err(AppError::bad_request("INVALID_QUERY", "搜索最多支持 16 个关键词、1024 字节"));
    }
    let patterns: Vec<_> = terms.iter().map(|t| format!("%{}%",
        t.replace('!', "!!").replace('%', "!%").replace('_', "!_"))).collect();
    let filter = |qb: &mut QueryBuilder<'_, Postgres>| {
        push_part_filters(qb, query, &attrs);
        for pattern in &patterns {
            qb.push(" AND p.search_doc LIKE ").push_bind(pattern.clone()).push(" ESCAPE '!'");
        }
    };

    // 总数
    let mut count_qb =
        QueryBuilder::<Postgres>::new("SELECT COUNT(*) FROM parts p JOIN categories c ON c.id = p.category_id");
    filter(&mut count_qb);
    let total: i64 = count_qb.build_query_scalar().fetch_one(&mut *conn).await?;

    // 当前页 id（排序键方向 + id 作为 tie-breaker，保证分页稳定）
    let page = query.page.max(1);
    let page_size = query.page_size.clamp(1, 200);
    let offset = (page - 1).saturating_mul(page_size);
    let mut qb = QueryBuilder::<Postgres>::new("");
    let rank = !terms.is_empty() && query.sort == PartSort::Relevance;
    if rank {
        // BM25 (k1=1.2, b=0.75)。每次查询只计算一次全库文档频率和平均字符长度。
        qb.push("WITH frequencies AS MATERIALIZED (
                    SELECT term, count(*)::float8 AS df FROM unnest(")
            .push_bind(terms.clone()).push("::text[], ").push_bind(patterns.clone())
            .push("::text[]) AS q(term,pattern)
                   JOIN parts d ON d.in_library=1 AND d.search_doc LIKE pattern ESCAPE '!'
                   GROUP BY term) ");
    }
    qb.push("SELECT p.id FROM parts p JOIN categories c ON c.id = p.category_id");
    if rank {
        qb.push(" CROSS JOIN (SELECT count(*)::float8 AS n, avg(length(search_doc))::float8 AS avgdl
                     FROM parts WHERE in_library=1) corpus
                  CROSS JOIN LATERAL (
                    SELECT sum(ln((n+1)/(df+0.5)) * tf*2.2 /
                        (tf+1.2*(0.25+0.75*length(p.search_doc)/greatest(avgdl,1)))) AS score
                    FROM frequencies
                    CROSS JOIN LATERAL (SELECT (length(p.search_doc) -
                        length(replace(p.search_doc,term,''))) / length(term) AS tf) hits
                  ) ranking");
    }
    filter(&mut qb);
    qb.push(" ORDER BY ");
    if rank {
        let dir = if query.desc { " DESC, " } else { " ASC, " };
        qb.push("translate(lower(p.value), 'µμ', 'uu') = ANY(")
            .push_bind(terms.clone()).push(") OR lower(p.mpn) = ANY(")
            .push_bind(terms.clone()).push(") OR lower(p.supplier_part) = ANY(")
            .push_bind(terms).push(")").push(dir).push("ranking.score").push(dir);
    }
    push_order(&mut qb, query.sort, query.desc);
    qb.push(" LIMIT ").push_bind(page_size);
    qb.push(" OFFSET ").push_bind(offset);
    let ids: Vec<i64> = qb.build_query_scalar().fetch_all(&mut *conn).await?;

    let items = load_parts(&mut conn, &ids).await?;
    let tags: Vec<(i64, i64, String)> = sqlx::query_as(
        "SELECT m.part_id, p.id, p.name FROM library_projects m JOIN projects p ON p.id = m.project_id
         WHERE m.part_id = ANY($1) ORDER BY p.name, p.id"
    ).bind(&ids).fetch_all(&mut *conn).await?;
    let mut projects_by_part = BTreeMap::<_, Vec<_>>::new();
    for (part, id, name) in tags {
        projects_by_part.entry(part).or_default().push(crate::api_types::ProjectRef { id, name });
    }
    Ok(PartListResponse {
        projects_by_part,
        items,
        total,
        page,
        page_size,
    })
}

// ---------------------------------------------------------------------------
// 创建 / 复用
// ---------------------------------------------------------------------------

/// 已有去重键的耐压与输入冲突时，为不同规格使用独立键，保留旧库键及引用。
pub(crate) async fn rated_key(
    conn: &mut PgConnection,
    key: String,
    voltage: Option<f64>,
    editing: Option<i64>,
) -> Result<String, AppError> {
    if voltage.is_none() && !key.starts_with("val:") {
        return Ok(key);
    }
    let suffix = voltage.map(|v| v.to_string()).unwrap_or_else(|| "unknown".into());
    let variant = format!("{key}|volts:{suffix}");
    let separate: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM parts p LEFT JOIN rated_parts r ON r.id = p.id
         WHERE p.dedupe_key = $1 OR (p.dedupe_key = $2 AND p.id IS DISTINCT FROM $4 AND r.volts IS DISTINCT FROM $3))"
    ).bind(&variant).bind(&key).bind(voltage).bind(editing).fetch_one(conn).await?;
    Ok(if separate { variant } else { key })
}

/// 分类推断：显式分类必须存在；缺省时按 `value + description` 推断分类名并在库中查 id。
async fn resolve_category_id(
    conn: &mut PgConnection,
    explicit: Option<i64>,
    value: &str,
    description: &str,
) -> Result<i64, AppError> {
    if let Some(cid) = explicit {
        crate::repo::categories::ensure_exists(conn, cid).await?;
        return Ok(cid);
    }
    let text = format!("{value} {description}");
    let name = crate::domain::category::infer_category(None, &[], "", &text);
    if let Some(id) = crate::repo::categories::find_id_by_name(conn, name).await? {
        return Ok(id);
    }
    // 极端情况（内置分类被删除/改名）：回落到默认分类
    if let Some(id) =
        crate::repo::categories::find_id_by_name(conn, crate::domain::category::DEFAULT_CATEGORY)
            .await?
    {
        return Ok(id);
    }
    Err(AppError::internal(
        "infer part category",
        "默认分类「机电/其他」不存在",
    ))
}

/// 复用已有物料：只补齐空字段、只添加缺失属性（不覆盖已有非空字段，category 不变）。
async fn reuse_part(
    conn: &mut PgConnection,
    existing_id: i64,
    incoming: &PartCore,
    resolved_attrs: &[ResolvedAttr],
) -> Result<(), AppError> {
    let existing = load_part_core(conn, existing_id)
        .await?
        .ok_or_else(|| {
            AppError::internal(
                "reuse part",
                format!("part {existing_id} missing after dedupe lookup"),
            )
        })?;
    let mut updated = existing.clone();
    let mut changed = false;
    macro_rules! fill {
        ($field:ident, $incoming:expr) => {
            if updated.$field.is_empty() && !$incoming.is_empty() {
                updated.$field = $incoming.clone();
                changed = true;
            }
        };
    }
    fill!(value, incoming.value);
    fill!(package, incoming.package);
    fill!(mpn, incoming.mpn);
    fill!(manufacturer, incoming.manufacturer);
    fill!(supplier, incoming.supplier);
    fill!(supplier_part, incoming.supplier_part);
    fill!(description, incoming.description);
    fill!(datasheet_url, incoming.datasheet_url);

    if changed {
        let now = now_iso();
        sqlx::query(
            "UPDATE parts SET value = $1, package = $2, mpn = $3, manufacturer = $4, supplier = $5, \
             supplier_part = $6, description = $7, datasheet_url = $8, updated_at = $9 WHERE id = $10",
        )
        .bind(&updated.value)
        .bind(&updated.package)
        .bind(&updated.mpn)
        .bind(&updated.manufacturer)
        .bind(&updated.supplier)
        .bind(&updated.supplier_part)
        .bind(&updated.description)
        .bind(&updated.datasheet_url)
        .bind(&now)
        .bind(existing_id)
        .execute(&mut *conn)
        .await?;
    }

    // 属性：只添加缺失 key，不覆盖已有值；已有 key 即使输入为空也不删除
    let existing_keys = crate::repo::attributes::existing_attribute_keys(conn, existing_id).await?;
    let mut attr_added = false;
    for r in resolved_attrs {
        if existing_keys.contains_key(&r.def.id) {
            continue;
        }
        let Some(value) = &r.value else { continue };
        crate::repo::attributes::upsert_attribute(conn, existing_id, &r.def, value).await?;
        attr_added = true;
    }
    if attr_added && !changed {
        sqlx::query("UPDATE parts SET updated_at = $1 WHERE id = $2")
            .bind(now_iso())
            .bind(existing_id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// 按去重键查找或创建物料（在调用方事务内执行，不自行 begin/commit）。
///
/// - 找到：只补齐空字段、只添加缺失属性，返回 `(id, true)`；
/// - 未找到：插入 part + 属性，返回 `(id, false)`；
/// - 未知属性 key → 400 `UNKNOWN_ATTRIBUTE`；显式分类不存在 → 404 `CATEGORY_NOT_FOUND`。
pub async fn find_or_create_part(
    conn: &mut PgConnection,
    input: &PartInput,
) -> Result<(i64, bool), AppError> {
    find_or_create_part_with_library(conn, input, false).await
}

/// 同 [`find_or_create_part`]，可指定新物料是否直接加入物料库（`in_library`）。
///
/// - 手动创建（POST /api/parts 或 MCP 创建）传 `true`；
/// - 工程 BOM 里手动新建的物料传 `false`（需要在工程页通过“添加到物料库”入库）。
pub async fn find_or_create_part_with_library(
    conn: &mut PgConnection,
    input: &PartInput,
    in_library: bool,
) -> Result<(i64, bool), AppError> {
    // 1) 规范化与校验
    let value = trim_to_string(input.value.as_deref());
    let package = trim_to_string(input.package.as_deref());
    let mpn = trim_to_string(input.mpn.as_deref());
    let manufacturer = trim_to_string(input.manufacturer.as_deref());
    let supplier = trim_to_string(input.supplier.as_deref());
    let supplier_part = normalize_supplier_part(input.supplier_part.as_deref().unwrap_or(""));
    let description = trim_to_string(input.description.as_deref());
    let datasheet_url = trim_to_string(input.datasheet_url.as_deref());
    let stock_qty = input.stock_qty.unwrap_or(0);

    if value.is_empty() && mpn.is_empty() && supplier_part.is_empty() {
        return Err(empty_part_error());
    }
    if !(0..=crate::repo::stock::MAX_STOCK_QTY).contains(&stock_qty) {
        return Err(AppError::bad_request(
            "INVALID_STOCK",
            format!(
                "库存数量必须在 0 到 {} 之间",
                crate::repo::stock::MAX_STOCK_QTY
            ),
        ));
    }

    // 2) 分类
    let category_id =
        resolve_category_id(conn, input.category_id, &value, &description).await?;

    // 3) 属性定义预解析（未知 key 立即失败，避免部分写入）
    let resolved_attrs =
        crate::repo::attributes::resolve_input_attributes(conn, input.attributes.as_ref()).await?;

    // 4) 去重键
    let key = dedupe_key(
        &value,
        &package,
        &mpn,
        &manufacturer,
        &supplier_part,
        category_id,
    );

    let voltage = resolved_attrs.iter().find(|a| a.def.key == "voltage_rating")
        .and_then(|a| a.value.as_deref()).and_then(|v| parse_for_unit(v, "V"));
    let key = rated_key(conn, key, voltage, None).await?;
    let incoming = PartCore {
        id: 0,
        dedupe_key: key.clone(),
        category_id,
        value,
        package,
        mpn,
        manufacturer,
        supplier,
        supplier_part,
        description,
        datasheet_url,
        stock_qty,
        in_library: if in_library { 1 } else { 0 },
        created_at: String::new(),
        updated_at: String::new(),
    };

    // 5) 查找 → 复用；未找到 → 插入。并发插入命中唯一键时重试一次查找。
    for _ in 0..2 {
        let existing_id: Option<i64> =
            sqlx::query_scalar("SELECT id FROM parts WHERE dedupe_key = $1")
                .bind(&key)
                .fetch_optional(&mut *conn)
                .await?;
        if let Some(existing_id) = existing_id {
            reuse_part(conn, existing_id, &incoming, &resolved_attrs).await?;
            if in_library && stock_qty > 0 {
                super::projects::stock_library_part(conn,&uuid::Uuid::new_v4().to_string(),None,existing_id,stock_qty,false).await?;
            }
            return Ok((existing_id, true));
        }

        let now = now_iso();
        let res = sqlx::query_scalar::<_, i64>(
            "INSERT INTO parts (dedupe_key, category_id, value, package, mpn, manufacturer, \
             supplier, supplier_part, description, datasheet_url, stock_qty, in_library, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) ON CONFLICT (dedupe_key) DO NOTHING RETURNING id",
        )
        .bind(&incoming.dedupe_key)
        .bind(incoming.category_id)
        .bind(&incoming.value)
        .bind(&incoming.package)
        .bind(&incoming.mpn)
        .bind(&incoming.manufacturer)
        .bind(&incoming.supplier)
        .bind(&incoming.supplier_part)
        .bind(&incoming.description)
        .bind(&incoming.datasheet_url)
        .bind(incoming.stock_qty)
        .bind(incoming.in_library)
        .bind(&now)
        .bind(&now)
        .fetch_optional(&mut *conn)
        .await?;
        let Some(new_id) = res else { continue };
        for r in &resolved_attrs {
            if let Some(value) = &r.value {
                crate::repo::attributes::upsert_attribute(conn, new_id, &r.def, value).await?;
            }
        }
        return Ok((new_id, false));
    }
    Err(AppError::internal(
        "find_or_create_part",
        "物料去重插入重试后仍未成功",
    ))
}

/// POST /api/parts：事务内查找或创建，提交后装配完整 Part。
pub async fn create_part(
    pool: &PgPool,
    input: &PartInput,
) -> Result<PartSaveResponse, AppError> {
    let mut tx = pool.begin().await?;
    let (id, reused) = find_or_create_part_with_library(&mut tx, input, true).await?;
    // 新建物料时若填写了初始库存，补写一条 set 流水（复用已有物料时不改库存）。
    let initial_stock = input.stock_qty.unwrap_or(0);
    if !reused && initial_stock > 0 {
        let batch_id = uuid::Uuid::new_v4().to_string();
        crate::repo::stock::write_movement(
            &mut tx,
            &batch_id,
            id,
            None,
            initial_stock,
            "set",
            "初始库存",
        )
        .await?;
    }
    tx.commit().await?;
    let mut conn = pool.acquire().await?;
    let part = load_part(&mut conn, id)
        .await?
        .ok_or_else(|| AppError::internal("load part after create", format!("part {id} missing")))?;
    Ok(PartSaveResponse { part, reused })
}

// ---------------------------------------------------------------------------
// PATCH / DELETE
// ---------------------------------------------------------------------------

/// PATCH /api/parts/{id}：None=不变、Some("")=清空；重算 dedupe_key；属性按语义写入/删除。
pub async fn update_part(
    pool: &PgPool,
    id: i64,
    input: &PartInput,
) -> Result<PartSaveResponse, AppError> {
    let mut tx = pool.begin().await?;
    let mut core = load_part_core(&mut tx, id).await?.ok_or_else(|| {
        AppError::not_found_code("PART_NOT_FOUND", format!("物料不存在：{id}"))
    })?;

    if let Some(v) = &input.value {
        core.value = v.trim().to_string();
    }
    if let Some(v) = &input.package {
        core.package = v.trim().to_string();
    }
    if let Some(v) = &input.mpn {
        core.mpn = v.trim().to_string();
    }
    if let Some(v) = &input.manufacturer {
        core.manufacturer = v.trim().to_string();
    }
    if let Some(v) = &input.supplier {
        core.supplier = v.trim().to_string();
    }
    if let Some(v) = &input.supplier_part {
        core.supplier_part = normalize_supplier_part(v);
    }
    if let Some(v) = &input.description {
        core.description = v.trim().to_string();
    }
    if let Some(v) = &input.datasheet_url {
        core.datasheet_url = v.trim().to_string();
    }
    let old_stock = core.stock_qty;
    let mut stock_delta: i64 = 0;
    if let Some(q) = input.stock_qty {
        if !(0..=crate::repo::stock::MAX_STOCK_QTY).contains(&q) {
            return Err(AppError::bad_request(
                "INVALID_STOCK",
                format!(
                    "库存数量必须在 0 到 {} 之间",
                    crate::repo::stock::MAX_STOCK_QTY
                ),
            ));
        }
        core.stock_qty = q;
        stock_delta = q - old_stock;
    }
    if let Some(cid) = input.category_id {
        crate::repo::categories::ensure_exists(&mut tx, cid).await?;
        core.category_id = cid;
    }

    if core.value.is_empty() && core.mpn.is_empty() && core.supplier_part.is_empty() {
        return Err(empty_part_error());
    }

    // 重算去重键并检查与其他物料的冲突
    let new_key = dedupe_key(
        &core.value,
        &core.package,
        &core.mpn,
        &core.manufacturer,
        &core.supplier_part,
        core.category_id,
    );
    let new_key = if let Some(raw) = input.attributes.as_ref().and_then(|a| a.get("voltage_rating")) {
        let voltage = raw.as_deref().and_then(|v| parse_for_unit(v,"V"));
        rated_key(&mut tx, new_key, voltage, Some(id)).await?
    } else if core.dedupe_key.starts_with(&format!("{new_key}|volts:")) {
        core.dedupe_key.clone()
    } else {new_key};
    let conflict: Option<i64> =
        sqlx::query_scalar("SELECT id FROM parts WHERE dedupe_key = $1 AND id <> $2")
            .bind(&new_key)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(existing_id) = conflict {
        return Err(duplicate_part_error(existing_id));
    }

    // 属性定义预解析（未知 key 在写库前失败）
    let resolved_attrs =
        crate::repo::attributes::resolve_input_attributes(&mut tx, input.attributes.as_ref())
            .await?;

    let now = now_iso();
    let res = sqlx::query(
        "UPDATE parts SET dedupe_key = $1, category_id = $2, value = $3, package = $4, mpn = $5, \
         manufacturer = $6, supplier = $7, supplier_part = $8, description = $9, datasheet_url = $10, \
         stock_qty = $11, updated_at = $12 WHERE id = $13",
    )
    .bind(&new_key)
    .bind(core.category_id)
    .bind(&core.value)
    .bind(&core.package)
    .bind(&core.mpn)
    .bind(&core.manufacturer)
    .bind(&core.supplier)
    .bind(&core.supplier_part)
    .bind(&core.description)
    .bind(&core.datasheet_url)
    .bind(core.stock_qty)
    .bind(&now)
    .bind(id)
    .execute(&mut *tx)
    .await;
    if let Err(err) = res {
        if is_unique_violation(&err) {
            tx.rollback().await?;
            let mut tx = pool.acquire().await?;
            let existing_id: Option<i64> =
                sqlx::query_scalar("SELECT id FROM parts WHERE dedupe_key = $1 AND id <> $2")
                    .bind(&new_key)
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await?;
            return Err(duplicate_part_error(existing_id.unwrap_or(0)));
        }
        return Err(AppError::from(err));
    }

    if stock_delta != 0 {
        let batch_id = uuid::Uuid::new_v4().to_string();
        crate::repo::stock::write_movement(
            &mut tx,
            &batch_id,
            id,
            None,
            stock_delta,
            "set",
            "编辑物料时调整库存",
        )
        .await?;
    }

    crate::repo::attributes::apply_attribute_changes(&mut tx, id, &resolved_attrs).await?;
    tx.commit().await?;

    let mut conn = pool.acquire().await?;
    let part = load_part(&mut conn, id)
        .await?
        .ok_or_else(|| AppError::internal("load part after update", format!("part {id} missing")))?;
    Ok(PartSaveResponse {
        part,
        reused: false,
    })
}

#[derive(Debug, FromRow)]
struct PartUsageSummaryRow {
    project_id: i64,
    project_name: String,
    qty: i64,
}

/// DELETE /api/parts/{id}?force=true：
/// 被 bom_items 引用且 force≠true → 409 `PART_IN_USE`（按工程聚合）；
/// force=true 时事务内删除该物料的所有 bom_items、再删物料，并更新受影响工程的 updated_at。
pub async fn delete_part(pool: &PgPool, id: i64, force: bool) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM parts WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found_code(
            "PART_NOT_FOUND",
            format!("物料不存在：{id}"),
        ));
    }

    let usages: Vec<PartUsageSummaryRow> = sqlx::query_as(
        "SELECT bi.project_id, pr.name AS project_name, SUM(bi.qty)::bigint AS qty \
         FROM bom_items bi JOIN projects pr ON pr.id = bi.project_id \
         WHERE bi.part_id = $1 GROUP BY bi.project_id, pr.name ORDER BY bi.project_id ASC",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;

    if !usages.is_empty() && !force {
        let projects: Vec<serde_json::Value> = usages
            .iter()
            .map(|u| {
                json!({
                    "project_id": u.project_id,
                    "project_name": u.project_name,
                    "qty": u.qty,
                })
            })
            .collect();
        return Err(AppError::conflict(
            "PART_IN_USE",
            format!("该物料被 {} 个工程引用，无法删除", usages.len()),
        )
        .with_details(json!({ "projects": projects })));
    }

    if !usages.is_empty() {
        let now = now_iso();
        for u in &usages {
            let manual: bool = sqlx::query_scalar("SELECT source_type = 'manual' FROM projects WHERE id = $1 FOR UPDATE")
                .bind(u.project_id).fetch_one(&mut *tx).await?;
            if !manual {
                return Err(AppError::conflict("IMPORT_REQUIRED", "该物料被导入工程引用，请从物料库移除库存"));
            }
            sqlx::query("UPDATE projects SET updated_at = $1 WHERE id = $2")
                .bind(&now)
                .bind(u.project_id)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("DELETE FROM bom_items WHERE part_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }

    crate::repo::attributes::delete_all_values(&mut tx, id).await?;
    sqlx::query("DELETE FROM parts WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// 路由层共用的 ID 解析（保持错误码统一）。
pub fn parse_id(raw: &str) -> Result<i64, AppError> {
    parse_path_id(raw, "物料")
}
