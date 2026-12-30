//! 工程（projects）与工程详情（BOM 明细）的数据库访问。

use crate::api_types::{
    BomItem, Part, ProjectCreate, ProjectDetail, ProjectPatch, ProjectSummary,
};
use crate::domain::designator::natural_cmp;
use crate::error::AppError;
use crate::repo::is_unique_violation;
use crate::util::now_iso;
use serde_json::json;
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use std::collections::HashMap;

/// 工程汇总行（含 BOM 聚合统计）。
#[derive(Debug, Clone, FromRow)]
pub struct ProjectSummaryRow {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub source_type: String,
    pub source_file: String,
    pub status: String,
    pub stock_consumed: i64,
    pub consumed_at: Option<String>,
    pub asset_count: i64,
    pub line_count: i64,
    pub part_count: i64,
    pub total_qty: i64,
    pub category_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

impl From<ProjectSummaryRow> for ProjectSummary {
    fn from(r: ProjectSummaryRow) -> Self {
        ProjectSummary {
            id: r.id,
            name: r.name,
            description: r.description,
            source_type: r.source_type,
            source_file: r.source_file,
            status: r.status,
            stock_consumed: r.stock_consumed != 0,
            consumed_at: r.consumed_at,
            asset_count: r.asset_count,
            shortage_count: 0,
            line_count: r.line_count,
            part_count: r.part_count,
            total_qty: r.total_qty,
            category_count: r.category_count,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

/// 工程汇总的公共 SELECT 前缀（FROM + LEFT JOIN，不含 WHERE/GROUP BY）。
const PROJECT_SUMMARY_SELECT: &str = "SELECT pr.id, pr.name, pr.description, pr.source_type, \
     pr.source_file, pr.status, pr.stock_consumed, pr.consumed_at, pr.created_at, pr.updated_at, \
     (SELECT COUNT(*) FROM project_assets pa WHERE pa.project_id = pr.id) AS asset_count, \
     COUNT(bi.id) AS line_count, \
     COUNT(DISTINCT bi.part_id) AS part_count, \
     COALESCE(SUM(bi.qty), 0) AS total_qty, \
     COUNT(DISTINCT p.category_id) AS category_count \
     FROM projects pr \
     LEFT JOIN bom_items bi ON bi.project_id = pr.id \
     LEFT JOIN parts p ON p.id = bi.part_id";

/// 列出全部工程汇总，按 updated_at desc, id desc。
pub async fn list_projects(
    conn: &mut SqliteConnection,
) -> Result<Vec<ProjectSummary>, AppError> {
    let sql = format!(
        "{PROJECT_SUMMARY_SELECT} GROUP BY pr.id ORDER BY pr.updated_at DESC, pr.id DESC"
    );
    let rows: Vec<ProjectSummaryRow> = sqlx::query_as(&sql).fetch_all(&mut *conn).await?;
    let mut projects: Vec<ProjectSummary> = rows.into_iter().map(ProjectSummary::from).collect();
    fill_shortage_counts(conn, &mut projects).await?;
    Ok(projects)
}

/// 读取单个工程汇总；不存在返回 None。
pub async fn get_project_summary(
    conn: &mut SqliteConnection,
    id: i64,
) -> Result<Option<ProjectSummary>, AppError> {
    let sql = format!("{PROJECT_SUMMARY_SELECT} WHERE pr.id = ? GROUP BY pr.id");
    let row: Option<ProjectSummaryRow> = sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    let Some(row) = row else { return Ok(None) };
    let mut projects = vec![ProjectSummary::from(row)];
    fill_shortage_counts(conn, &mut projects).await?;
    Ok(projects.pop())
}

/// 统计未扣减工程的缺料行数。
///
/// - 正式（active）且未扣减：缺料行 = 可用量 < 0 的行（可用量已扣除本工程自己的占用）；
/// - 草稿（draft）：缺料行 = BOM 行用量 > 当前可用量的行（草稿不占库存，仅做可装配性提示）；
/// - 已扣减：缺料行恒为 0。
async fn fill_shortage_counts(
    conn: &mut SqliteConnection,
    projects: &mut [ProjectSummary],
) -> Result<(), AppError> {
    if projects.is_empty() {
        return Ok(());
    }
    let rows: Vec<(i64, String, i64, i64, i64)> = sqlx::query_as(
        "SELECT pr.id AS project_id, pr.status AS status, bi.qty AS item_qty, p.stock_qty AS stock_qty, \
         (SELECT COALESCE(SUM(bi2.qty), 0) FROM bom_items bi2 \
          JOIN projects pr2 ON pr2.id = bi2.project_id \
          WHERE bi2.part_id = p.id AND pr2.status = 'active' AND pr2.stock_consumed = 0) AS reserved_qty \
         FROM projects pr \
         JOIN bom_items bi ON bi.project_id = pr.id \
         JOIN parts p ON p.id = bi.part_id \
         WHERE pr.stock_consumed = 0",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut counts: HashMap<i64, i64> = HashMap::new();
    for (project_id, status, item_qty, stock_qty, reserved_qty) in rows {
        let available = stock_qty - reserved_qty;
        let is_short = if status == "active" {
            available < 0
        } else {
            item_qty > available
        };
        if is_short {
            *counts.entry(project_id).or_insert(0) += 1;
        }
    }
    for p in projects.iter_mut() {
        p.shortage_count = if p.stock_consumed {
            0
        } else {
            counts.get(&p.id).copied().unwrap_or(0)
        };
    }
    Ok(())
}

/// 校验工程状态取值（`active` | `draft`）；None 时默认 `active`。
pub fn normalize_project_status(raw: Option<&str>) -> Result<&'static str, AppError> {
    match raw.map(str::trim) {
        None | Some("") | Some("active") => Ok("active"),
        Some("draft") => Ok("draft"),
        Some(other) => Err(AppError::bad_request(
            "INVALID_PROJECT_STATUS",
            format!("工程状态只能是 active 或 draft，收到：{other}"),
        )),
    }
}

/// 已装配扣减库存的工程禁止修改 BOM（返回 409 `PROJECT_CONSUMED`）。
pub async fn ensure_not_consumed(conn: &mut SqliteConnection, id: i64) -> Result<(), AppError> {
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT stock_consumed, name FROM projects WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    match row {
        None => Err(AppError::not_found_code(
            "PROJECT_NOT_FOUND",
            format!("工程不存在：{id}"),
        )),
        Some((consumed, name)) if consumed != 0 => Err(AppError::conflict(
            "PROJECT_CONSUMED",
            format!("工程「{name}」已装配扣减库存，BOM 已锁定；如需修改请先撤销扣减"),
        )),
        _ => Ok(()),
    }
}

/// 确保工程存在，否则 404 `PROJECT_NOT_FOUND`。
pub async fn ensure_project_exists(conn: &mut SqliteConnection, id: i64) -> Result<(), AppError> {
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM projects WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    if found.is_none() {
        return Err(AppError::not_found_code(
            "PROJECT_NOT_FOUND",
            format!("工程不存在：{id}"),
        ));
    }
    Ok(())
}

/// 刷新工程的 updated_at。
pub async fn touch_project(conn: &mut SqliteConnection, id: i64) -> Result<(), AppError> {
    sqlx::query("UPDATE projects SET updated_at = ? WHERE id = ?")
        .bind(now_iso())
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// 按名称（NOCASE）查找工程 id；可排除某个 id（改名时用）。
pub async fn find_project_by_name(
    conn: &mut SqliteConnection,
    name: &str,
    exclude_id: Option<i64>,
) -> Result<Option<i64>, AppError> {
    let id: Option<i64> = match exclude_id {
        Some(ex) => {
            sqlx::query_scalar("SELECT id FROM projects WHERE name = ? COLLATE NOCASE AND id <> ?")
                .bind(name)
                .bind(ex)
                .fetch_optional(&mut *conn)
                .await?
        }
        None => {
            sqlx::query_scalar("SELECT id FROM projects WHERE name = ? COLLATE NOCASE")
                .bind(name)
                .fetch_optional(&mut *conn)
                .await?
        }
    };
    Ok(id)
}

/// 校验并 trim 工程名称（非空、≤ 100 字符）。
pub fn validate_project_name(raw: &str) -> Result<String, AppError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(AppError::bad_request(
            "PROJECT_NAME_REQUIRED",
            "工程名称不能为空",
        ));
    }
    if name.chars().count() > 100 {
        return Err(AppError::bad_request(
            "PROJECT_NAME_TOO_LONG",
            "工程名称不能超过 100 个字符",
        ));
    }
    Ok(name.to_string())
}

fn project_name_exists_error(name: &str, existing_id: i64) -> AppError {
    AppError::conflict("PROJECT_NAME_EXISTS", format!("已存在同名工程：{name}"))
        .with_details(json!({ "existing_project_id": existing_id }))
}

/// 新建工程（source_type='manual'）。
pub async fn create_project(
    pool: &SqlitePool,
    input: &ProjectCreate,
) -> Result<ProjectSummary, AppError> {
    let name = validate_project_name(&input.name)?;
    let description = input
        .description
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let status = normalize_project_status(input.status.as_deref())?;
    let mut tx = pool.begin().await?;
    if let Some(existing) = find_project_by_name(&mut tx, &name, None).await? {
        return Err(project_name_exists_error(&name, existing));
    }
    let now = now_iso();
    let res = sqlx::query(
        "INSERT INTO projects (name, description, source_type, source_file, status, created_at, updated_at) \
         VALUES (?, ?, 'manual', '', ?, ?, ?)",
    )
    .bind(&name)
    .bind(&description)
    .bind(status)
    .bind(&now)
    .bind(&now)
    .execute(&mut *tx)
    .await;
    let res = match res {
        Ok(r) => r,
        Err(err) if is_unique_violation(&err) => {
            let existing = find_project_by_name(&mut tx, &name, None).await?.unwrap_or(0);
            return Err(project_name_exists_error(&name, existing));
        }
        Err(err) => return Err(AppError::from(err)),
    };
    let id = res.last_insert_rowid();
    tx.commit().await?;
    let mut conn = pool.acquire().await?;
    get_project_summary(&mut conn, id)
        .await?
        .ok_or_else(|| AppError::internal("load project after create", format!("id {id}")))
}

/// 修改工程名称 / 描述，更新 updated_at。
pub async fn update_project(
    pool: &SqlitePool,
    id: i64,
    input: &ProjectPatch,
) -> Result<ProjectSummary, AppError> {
    let mut tx = pool.begin().await?;
    let existing: Option<(String, String, String, i64)> =
        sqlx::query_as("SELECT name, description, status, stock_consumed FROM projects WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((old_name, old_description, old_status, stock_consumed)) = existing else {
        return Err(AppError::not_found_code(
            "PROJECT_NOT_FOUND",
            format!("工程不存在：{id}"),
        ));
    };

    let name = match &input.name {
        Some(raw) => {
            let name = validate_project_name(raw)?;
            if let Some(other) = find_project_by_name(&mut tx, &name, Some(id)).await? {
                return Err(project_name_exists_error(&name, other));
            }
            name
        }
        None => old_name,
    };
    let description = match &input.description {
        Some(d) => d.trim().to_string(),
        None => old_description,
    };
    let status = match &input.status {
        Some(raw) => {
            let next = normalize_project_status(Some(raw.as_str()))?;
            if stock_consumed != 0 && next != old_status {
                return Err(AppError::conflict(
                    "PROJECT_CONSUMED",
                    "该工程已装配扣减库存，不能切换状态；如需调整请先撤销扣减",
                ));
            }
            next.to_string()
        }
        None => old_status,
    };
    let now = now_iso();
    let res = sqlx::query(
        "UPDATE projects SET name = ?, description = ?, status = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&name)
    .bind(&description)
    .bind(&status)
    .bind(&now)
    .bind(id)
    .execute(&mut *tx)
    .await;
    if let Err(err) = res {
        if is_unique_violation(&err) {
            let other = find_project_by_name(&mut tx, &name, Some(id)).await?.unwrap_or(0);
            return Err(project_name_exists_error(&name, other));
        }
        return Err(AppError::from(err));
    }
    tx.commit().await?;
    let mut conn = pool.acquire().await?;
    get_project_summary(&mut conn, id)
        .await?
        .ok_or_else(|| AppError::internal("load project after update", format!("id {id}")))
}

/// 删除工程：级联删除 bom_items，不删除物料。不存在返回 404。
pub async fn delete_project(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM projects WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found_code(
            "PROJECT_NOT_FOUND",
            format!("工程不存在：{id}"),
        ));
    }
    sqlx::query("DELETE FROM bom_items WHERE project_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM projects WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Debug, FromRow)]
struct ProjectItemRow {
    id: i64,
    project_id: i64,
    part_id: i64,
    designators: String,
    qty: i64,
    note: String,
    assembly: String,
    confirm_status: String,
    created_at: String,
    updated_at: String,
    category_sort_order: i32,
    category_name: String,
}

/// 位号排序键：取 designators 的第一个位号（逗号分隔）。
fn designator_sort_key(designators: &str) -> &str {
    designators
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
}

/// 读取工程详情：工程汇总 + BOM 行（每行带完整 Part）。
///
/// 排序：category.sort_order ASC、category.name ASC、位号自然排序（先比首个位号再比整串），
/// 最后以 item id 兜底保证稳定。导出 CSV 与 GET /api/projects/{id} 共用此结果。
pub async fn load_project_detail(
    conn: &mut SqliteConnection,
    project_id: i64,
) -> Result<ProjectDetail, AppError> {
    let project = get_project_summary(conn, project_id).await?.ok_or_else(|| {
        AppError::not_found_code("PROJECT_NOT_FOUND", format!("工程不存在：{project_id}"))
    })?;

    let mut rows: Vec<ProjectItemRow> = sqlx::query_as(
        "SELECT bi.id, bi.project_id, bi.part_id, bi.designators, bi.qty, bi.note, \
         bi.assembly, bi.confirm_status, bi.created_at, bi.updated_at, \
         c.sort_order AS category_sort_order, c.name AS category_name \
         FROM bom_items bi \
         JOIN parts p ON p.id = bi.part_id \
         JOIN categories c ON c.id = p.category_id \
         WHERE bi.project_id = ? ORDER BY bi.id ASC",
    )
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;

    rows.sort_by(|a, b| {
        a.category_sort_order
            .cmp(&b.category_sort_order)
            .then_with(|| a.category_name.cmp(&b.category_name))
            .then_with(|| {
                natural_cmp(
                    designator_sort_key(&a.designators),
                    designator_sort_key(&b.designators),
                )
            })
            .then_with(|| natural_cmp(&a.designators, &b.designators))
            .then_with(|| a.id.cmp(&b.id))
    });

    let part_ids: Vec<i64> = rows.iter().map(|r| r.part_id).collect();
    let parts = crate::repo::parts::load_parts(conn, &part_ids).await?;
    let part_map: HashMap<i64, Part> = parts.into_iter().map(|p| (p.id, p)).collect();

    let mut items = Vec::with_capacity(rows.len());
    for r in rows {
        let Some(part) = part_map.get(&r.part_id).cloned() else {
            continue;
        };
        items.push(BomItem {
            id: r.id,
            project_id: r.project_id,
            part_id: r.part_id,
            designators: r.designators,
            qty: r.qty,
            note: r.note,
            assembly: r.assembly,
            confirm_status: r.confirm_status,
            created_at: r.created_at,
            updated_at: r.updated_at,
            part,
        });
    }
    let assets = crate::repo::assets::list_asset_meta(conn, project_id).await?;
    Ok(ProjectDetail {
        project,
        items,
        assets,
    })
}
