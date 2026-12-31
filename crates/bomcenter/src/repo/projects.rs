//! 工程（projects）与工程详情（BOM 明细）的数据库访问。

use crate::api_types::{
    AddToLibraryItem, AddToLibraryResponse, BomItem, Part, ProjectCreate, ProjectDetail,
    ProjectPatch, ProjectSummary,
};
use crate::domain::designator::natural_cmp;
use crate::error::AppError;
use crate::repo::is_unique_violation;
use crate::util::now_iso;
use serde_json::json;
use sqlx::{FromRow, PgConnection, PgPool};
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
    pub pending_part_count: i64,
    pub has_board_model: i64,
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
            pending_part_count: r.pending_part_count,
            has_board_model: r.has_board_model != 0,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

/// 工程汇总的公共 SELECT 前缀（FROM + LEFT JOIN，不含 WHERE/GROUP BY）。
const PROJECT_SUMMARY_SELECT: &str = "SELECT pr.id, pr.name, pr.description, pr.source_type, \
     pr.source_file, pr.status, pr.stock_consumed, pr.consumed_at, pr.created_at, pr.updated_at, \
     (SELECT COUNT(*) FROM project_assets pa WHERE pa.project_id = pr.id) AS asset_count, \
     (SELECT COUNT(DISTINCT bi_p.part_id) FROM bom_items bi_p \
      JOIN parts p_p ON p_p.id = bi_p.part_id \
      WHERE bi_p.project_id = pr.id AND p_p.in_library = 0) AS pending_part_count, \
     CASE WHEN pr.board_model IS NOT NULL AND pr.board_model <> '' THEN 1 ELSE 0 END::bigint AS has_board_model, \
     COUNT(bi.id) AS line_count, \
     COUNT(DISTINCT bi.part_id) AS part_count, \
     COALESCE(SUM(bi.qty)::bigint, 0) AS total_qty, \
     COUNT(DISTINCT p.category_id) AS category_count \
     FROM projects pr \
     LEFT JOIN bom_items bi ON bi.project_id = pr.id \
     LEFT JOIN parts p ON p.id = bi.part_id";

/// 列出全部工程汇总，按 updated_at desc, id desc。
pub async fn list_projects(
    conn: &mut PgConnection,
) -> Result<Vec<ProjectSummary>, AppError> {
    let sql = format!(
        "{PROJECT_SUMMARY_SELECT} GROUP BY pr.id ORDER BY pr.sort_order ASC NULLS FIRST, pr.updated_at DESC, pr.id DESC"
    );
    let rows: Vec<ProjectSummaryRow> = sqlx::query_as(&sql).fetch_all(&mut *conn).await?;
    let mut projects: Vec<ProjectSummary> = rows.into_iter().map(ProjectSummary::from).collect();
    fill_shortage_counts(conn, &mut projects).await?;
    Ok(projects)
}

/// 读取单个工程汇总；不存在返回 None。
pub async fn get_project_summary(
    conn: &mut PgConnection,
    id: i64,
) -> Result<Option<ProjectSummary>, AppError> {
    let sql = format!("{PROJECT_SUMMARY_SELECT} WHERE pr.id = $1 GROUP BY pr.id");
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
/// - 未扣减工程按全局可用量是否为负判定。
async fn fill_shortage_counts(
    conn: &mut PgConnection,
    projects: &mut [ProjectSummary],
) -> Result<(), AppError> {
    if projects.is_empty() {
        return Ok(());
    }
    let rows: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT pr.id AS project_id, p.stock_qty AS stock_qty, \
         (SELECT COALESCE(SUM(bi2.qty)::bigint, 0) FROM bom_items bi2 \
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
    for (project_id, stock_qty, reserved_qty) in rows {
        if stock_qty < reserved_qty {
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

/// 兼容旧客户端的 active 字段。
pub fn normalize_project_status(raw: Option<&str>) -> Result<&'static str, AppError> {
    match raw.map(str::trim) {
        None | Some("") | Some("active") => Ok("active"),
        Some(other) => Err(AppError::bad_request(
            "INVALID_PROJECT_STATUS",
            format!("工程状态只能是 active，收到：{other}"),
        )),
    }
}

/// 已装配扣减库存的工程禁止修改 BOM（返回 409 `PROJECT_CONSUMED`）。
pub async fn ensure_not_consumed(conn: &mut PgConnection, id: i64) -> Result<(), AppError> {
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT stock_consumed, name FROM projects WHERE id = $1 FOR UPDATE")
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
pub async fn ensure_project_exists(conn: &mut PgConnection, id: i64) -> Result<(), AppError> {
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM projects WHERE id = $1")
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
pub async fn touch_project(conn: &mut PgConnection, id: i64) -> Result<(), AppError> {
    sqlx::query("UPDATE projects SET updated_at = $1 WHERE id = $2")
        .bind(now_iso())
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// 按名称（NOCASE）查找工程 id；可排除某个 id（改名时用）。
pub async fn find_project_by_name(
    conn: &mut PgConnection,
    name: &str,
    exclude_id: Option<i64>,
) -> Result<Option<i64>, AppError> {
    let id: Option<i64> = match exclude_id {
        Some(ex) => {
            sqlx::query_scalar("SELECT id FROM projects WHERE lower(name) = lower($1) AND id <> $2")
                .bind(name)
                .bind(ex)
                .fetch_optional(&mut *conn)
                .await?
        }
        None => {
            sqlx::query_scalar("SELECT id FROM projects WHERE lower(name) = lower($1)")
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
    pool: &PgPool,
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
    let res = sqlx::query_scalar::<_, i64>(
        "INSERT INTO projects (name, description, source_type, source_file, status, created_at, updated_at) \
         VALUES ($1, $2, 'manual', '', $3, $4, $5) RETURNING id",
    )
    .bind(&name)
    .bind(&description)
    .bind(status)
    .bind(&now)
    .bind(&now)
    .fetch_one(&mut *tx)
    .await;
    let res = match res {
        Ok(r) => r,
        Err(err) if is_unique_violation(&err) => {
            tx.rollback().await?;
            let mut tx = pool.acquire().await?;
            let existing = find_project_by_name(&mut tx, &name, None).await?.unwrap_or(0);
            return Err(project_name_exists_error(&name, existing));
        }
        Err(err) => return Err(AppError::from(err)),
    };
    let id = res;
    tx.commit().await?;
    let mut conn = pool.acquire().await?;
    get_project_summary(&mut conn, id)
        .await?
        .ok_or_else(|| AppError::internal("load project after create", format!("id {id}")))
}

/// 修改工程名称 / 描述，更新 updated_at。
pub async fn update_project(
    pool: &PgPool,
    id: i64,
    input: &ProjectPatch,
) -> Result<ProjectSummary, AppError> {
    let mut tx = pool.begin().await?;
    let existing: Option<(String, String)> =
        sqlx::query_as("SELECT name, description FROM projects WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((old_name, old_description)) = existing else {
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
    normalize_project_status(input.status.as_deref())?;
    let now = now_iso();
    let res = sqlx::query(
        "UPDATE projects SET name = $1, description = $2, updated_at = $3 WHERE id = $4",
    )
    .bind(&name)
    .bind(&description)
    .bind(&now)
    .bind(id)
    .execute(&mut *tx)
    .await;
    if let Err(err) = res {
        if is_unique_violation(&err) {
            tx.rollback().await?;
            let mut tx = pool.acquire().await?;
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
pub async fn delete_project(pool: &PgPool, id: i64) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM projects WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found_code(
            "PROJECT_NOT_FOUND",
            format!("工程不存在：{id}"),
        ));
    }
    sqlx::query("DELETE FROM bom_items WHERE project_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM projects WHERE id = $1")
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
    conn: &mut PgConnection,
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
         WHERE bi.project_id = $1 ORDER BY bi.id ASC",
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
            is_shortage: false,
            shortage_qty: 0,
            part,
        });
    }
    for item in &mut items {
        item.is_shortage = !project.stock_consumed && item.part.available_qty < 0;
        item.shortage_qty = if item.is_shortage { -item.part.available_qty } else { 0 };
    }
    let assets = crate::repo::assets::list_asset_meta(conn, project_id).await?;
    Ok(ProjectDetail {
        project,
        items,
        assets,
    })
}

/// 把工程 BOM 中尚未入库的物料加入物料库，并按本次填写的数量设置现有库存。
///
/// - 只允许工程 BOM 内出现的物料；
/// - 已入库物料计入 `skipped`（不改变库存）；
/// - 每个新入库物料写一条 `set` 类型库存流水（关联本工程）。
pub async fn add_parts_to_library(
    pool: &PgPool,
    project_id: i64,
    items: &[AddToLibraryItem],
    restock: bool,
) -> Result<AddToLibraryResponse, AppError> {
    let mut tx = pool.begin().await?;
    ensure_project_exists(&mut tx, project_id).await?;
    let project_parts: Vec<i64> =
        sqlx::query_scalar("SELECT DISTINCT part_id FROM bom_items WHERE project_id = $1")
            .bind(project_id)
            .fetch_all(&mut *tx)
            .await?;
    let project_part_set: std::collections::HashSet<i64> = project_parts.into_iter().collect();
    let mut seen: std::collections::HashSet<i64> = std::collections::HashSet::new();
    let batch_id = uuid::Uuid::new_v4().to_string();
    let mut requested_ids: Vec<i64> = Vec::new();
    let mut added = 0i64;
    let mut skipped = 0i64;
    let mut ordered = items.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|item| item.part_id);
    for item in ordered {
        if !(1..=crate::repo::stock::MAX_STOCK_QTY).contains(&item.qty) {
            return Err(AppError::bad_request(
                "INVALID_QTY",
                format!(
                    "入库数量必须在 1 到 {} 之间",
                    crate::repo::stock::MAX_STOCK_QTY
                ),
            ));
        }
        if !project_part_set.contains(&item.part_id) {
            return Err(AppError::bad_request(
                "PART_NOT_IN_PROJECT",
                format!("物料 {} 不在该工程 BOM 中", item.part_id),
            ));
        }
        if !seen.insert(item.part_id) {
            continue;
        }
        requested_ids.push(item.part_id);
        if stock_library_part(&mut tx, &batch_id, Some(project_id), item.part_id, item.qty, restock).await? {
            added += 1;
        } else {
            skipped += 1;
        }
    }
    touch_project(&mut tx, project_id).await?;
    tx.commit().await?;
    let mut conn = pool.acquire().await?;
    let parts = crate::repo::parts::load_parts(&mut conn, &requested_ids).await?;
    Ok(AddToLibraryResponse {
        added,
        skipped,
        parts,
    })
}

/// 默认跳过已入库物料。用户确认补货时按增量写流水，不覆盖原库存。
pub(crate) async fn stock_library_part(
    conn: &mut PgConnection,
    batch_id: &str,
    project_id: Option<i64>,
    part_id: i64,
    qty: i64,
    restock: bool,
) -> Result<bool, AppError> {
    let old: Option<i64> = sqlx::query_scalar(
        "SELECT stock_qty FROM parts WHERE id = $1 AND (in_library = 0 OR $2) FOR UPDATE",
    )
    .bind(part_id)
    .bind(restock)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(old) = old else { return Ok(false) };
    let next = old.saturating_add(qty);
    if qty <= 0 || next > crate::repo::stock::MAX_STOCK_QTY {
        return Err(AppError::bad_request("INVALID_QTY", "合并后的入库数量超出允许范围"));
    }
    sqlx::query("UPDATE parts SET in_library = 1, stock_qty = $1, updated_at = $2 WHERE id = $3")
        .bind(next)
        .bind(now_iso())
        .bind(part_id)
        .execute(&mut *conn)
        .await?;
    crate::repo::stock::write_movement(
        conn, batch_id, part_id, project_id, qty,
        if old == 0 { "set" } else { "adjust" }, "BOM 入库",
    ).await?;
    Ok(true)
}

/// 读取工程的 PCB 3D 模型 JSON；无模型/工程不存在分别返回 404。
pub async fn load_board_model(pool: &PgPool, project_id: i64) -> Result<String, AppError> {
    let row: Option<Option<String>> =
        sqlx::query_scalar("SELECT board_model FROM projects WHERE id = $1")
            .bind(project_id)
            .fetch_optional(pool)
            .await?;
    match row {
        None => Err(AppError::not_found_code(
            "PROJECT_NOT_FOUND",
            format!("工程不存在：{project_id}"),
        )),
        Some(Some(json)) if !json.trim().is_empty() => Ok(json),
        Some(_) => Err(AppError::not_found_code(
            "BOARD3D_NOT_FOUND",
            "该工程没有可用的 PCB 3D 数据",
        )),
    }
}
