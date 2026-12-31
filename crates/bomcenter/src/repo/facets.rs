//! Facets（筛选项与统计）的聚合查询。

use crate::api_types::{
    AttributeFacet, FacetValue, FacetsResponse, ProjectRef, Stats, ValueCount,
};
use crate::error::AppError;
use sqlx::{FromRow, SqliteConnection};
use std::collections::HashMap;

#[derive(Debug, FromRow)]
struct ValueCountRow {
    value: String,
    count: i64,
}

#[derive(Debug, FromRow)]
struct ProjectRefRow {
    id: i64,
    name: String,
}

#[derive(Debug, FromRow)]
struct AttrValueRow {
    attribute_id: i64,
    value_text: String,
    value_num: Option<f64>,
    count: i64,
}

#[derive(Debug, FromRow)]
struct AttrMinMaxRow {
    attribute_id: i64,
    min_num: Option<f64>,
    max_num: Option<f64>,
}

/// 每个 facet 列表最多返回的取值个数。
const FACET_VALUE_LIMIT: usize = 200;

/// 按“出现次数降序、取值升序”取前 200 个非空字段取值。
async fn top_values(
    conn: &mut SqliteConnection,
    column: &str,
) -> Result<Vec<ValueCount>, AppError> {
    // column 只来自本模块内部常量调用，不拼接用户输入
    let sql = format!(
        "SELECT {column} AS value, COUNT(*) AS count FROM parts \
         WHERE {column} <> '' AND in_library = 1 GROUP BY {column} \
         ORDER BY COUNT(*) DESC, {column} ASC LIMIT {FACET_VALUE_LIMIT}"
    );
    let rows: Vec<ValueCountRow> = sqlx::query_as(&sql).fetch_all(&mut *conn).await?;
    Ok(rows
        .into_iter()
        .map(|r| ValueCount {
            value: r.value,
            count: r.count,
        })
        .collect())
}

/// 组装 GET /api/facets 所需全部数据。
pub async fn build_facets(conn: &mut SqliteConnection) -> Result<FacetsResponse, AppError> {
    // 1) 统计
    let parts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM parts WHERE in_library = 1")
        .fetch_one(&mut *conn)
        .await?;
    let projects: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects")
        .fetch_one(&mut *conn)
        .await?;
    let bom_items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bom_items")
        .fetch_one(&mut *conn)
        .await?;
    let used_parts: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT bi.part_id) FROM bom_items bi \
         JOIN parts p ON p.id = bi.part_id WHERE p.in_library = 1",
    )
            .fetch_one(&mut *conn)
            .await?;
    let total_stock: i64 =
        sqlx::query_scalar("SELECT COALESCE(SUM(stock_qty), 0) FROM parts WHERE in_library = 1")
            .fetch_one(&mut *conn)
            .await?;
    // 低库存/缺料物料：可用量（现有 − 已占用）<= 0 的物料数
    let low_stock_parts: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM parts p \
         WHERE p.in_library = 1 AND (p.stock_qty - (SELECT COALESCE(SUM(bi.qty), 0) FROM bom_items bi \
             JOIN projects pr ON pr.id = bi.project_id \
             WHERE bi.part_id = p.id AND pr.status = 'active' AND pr.stock_consumed = 0)) <= 0",
    )
    .fetch_one(&mut *conn)
    .await?;
    let stats = Stats {
        parts,
        projects,
        bom_items,
        used_parts,
        unused_parts: parts - used_parts,
        total_stock,
        low_stock_parts,
    };

    // 2) 分类（含物料数）
    let categories = crate::repo::categories::list_categories(conn).await?;

    // 3) 厂家 / 封装
    let manufacturers = top_values(conn, "manufacturer").await?;
    let packages = top_values(conn, "package").await?;

    // 4) 工程引用
    let project_rows: Vec<ProjectRefRow> =
        sqlx::query_as("SELECT id, name FROM projects ORDER BY name COLLATE NOCASE ASC, id ASC")
            .fetch_all(&mut *conn)
            .await?;
    let projects_ref = project_rows
        .into_iter()
        .map(|r| ProjectRef {
            id: r.id,
            name: r.name,
        })
        .collect();

    // 5) 属性定义 + 取值分布 + 数值范围
    let defs = crate::repo::attributes::load_defs(conn).await?;

    let value_rows: Vec<AttrValueRow> = sqlx::query_as(
        "SELECT pa.attribute_id AS attribute_id, pa.value_text AS value_text, \
         pa.value_num AS value_num, COUNT(*) AS count \
         FROM part_attributes pa JOIN parts p ON p.id = pa.part_id \
         WHERE p.in_library = 1 GROUP BY pa.attribute_id, pa.value_text, pa.value_num \
         ORDER BY COUNT(*) DESC, pa.value_text ASC",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut values_by_attr: HashMap<i64, Vec<FacetValue>> = HashMap::new();
    for r in value_rows {
        let entry = values_by_attr.entry(r.attribute_id).or_default();
        if entry.len() < FACET_VALUE_LIMIT {
            entry.push(FacetValue {
                value: r.value_text,
                value_num: r.value_num,
                count: r.count,
            });
        }
    }

    let minmax_rows: Vec<AttrMinMaxRow> = sqlx::query_as(
        "SELECT pa.attribute_id AS attribute_id, MIN(pa.value_num) AS min_num, \
         MAX(pa.value_num) AS max_num FROM part_attributes pa \
         JOIN parts p ON p.id = pa.part_id WHERE p.in_library = 1 AND pa.value_num IS NOT NULL \
         GROUP BY pa.attribute_id",
    )
    .fetch_all(&mut *conn)
    .await?;
    let minmax_map: HashMap<i64, (Option<f64>, Option<f64>)> = minmax_rows
        .into_iter()
        .map(|r| (r.attribute_id, (r.min_num, r.max_num)))
        .collect();

    let mut attributes = Vec::with_capacity(defs.len());
    for def in defs {
        // 只对 filterable 的属性填 values；非 filterable 返回空数组
        let values = if def.filterable {
            values_by_attr.remove(&def.id).unwrap_or_default()
        } else {
            Vec::new()
        };
        let (min, max) = if def.data_type == "number" {
            minmax_map.get(&def.id).copied().unwrap_or((None, None))
        } else {
            (None, None)
        };
        attributes.push(AttributeFacet {
            id: def.id,
            key: def.key,
            label: def.label,
            unit: def.unit,
            data_type: def.data_type,
            filterable: def.filterable,
            sort_order: def.sort_order,
            values,
            min,
            max,
        });
    }

    Ok(FacetsResponse {
        stats,
        categories,
        manufacturers,
        packages,
        projects: projects_ref,
        attributes,
    })
}
