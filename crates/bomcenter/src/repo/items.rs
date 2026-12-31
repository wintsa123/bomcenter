//! 工程 BOM 行（bom_items）的数据库访问：新增（同物料合并）、修改（含替换物料合并）、删除。

use crate::api_types::{BomItem, BomItemCreate, BomItemPatch};
use crate::domain::designator::{
    count_designators, natural_cmp, normalize_designators, parse_designators,
};
use crate::error::AppError;
use crate::repo::projects;
use crate::util::now_iso;
use sqlx::{FromRow, PgConnection, PgPool};

/// bom_items 表的行（不含 part）。
#[derive(Debug, Clone, FromRow)]
pub struct BomItemRow {
    pub id: i64,
    pub project_id: i64,
    pub part_id: i64,
    pub designators: String,
    pub qty: i64,
    pub note: String,
    pub assembly: String,
    pub confirm_status: String,
    pub created_at: String,
    pub updated_at: String,
}

impl BomItemRow {
    fn into_api(self, part: crate::api_types::Part) -> BomItem {
        BomItem {
            id: self.id,
            project_id: self.project_id,
            part_id: self.part_id,
            designators: self.designators,
            qty: self.qty,
            note: self.note,
            assembly: self.assembly,
            confirm_status: self.confirm_status,
            created_at: self.created_at,
            updated_at: self.updated_at,
            is_shortage: false,
            shortage_qty: 0,
            part,
        }
    }
}

const BOM_ITEM_COLUMNS: &str =
    "id, project_id, part_id, designators, qty, note, assembly, confirm_status, created_at, updated_at";

async fn ensure_manual(conn: &mut PgConnection, id: i64) -> Result<(), AppError> {
    projects::ensure_not_consumed(conn, id).await?;
    let manual: bool = sqlx::query_scalar("SELECT source_type = 'manual' FROM projects WHERE id = $1")
        .bind(id).fetch_one(conn).await?;
    if !manual {
        return Err(AppError::conflict("IMPORT_REQUIRED", "请通过导入工程文件更新明细"));
    }
    Ok(())
}

fn part_required_error() -> AppError {
    AppError::bad_request("PART_REQUIRED", "必须提供 part_id 或 new_part 之一")
}

fn part_conflict_error() -> AppError {
    AppError::bad_request("PART_CONFLICT", "part_id 与 new_part 不能同时提供")
}

fn item_not_found(item_id: i64) -> AppError {
    AppError::not_found_code("ITEM_NOT_FOUND", format!("BOM 行不存在：{item_id}"))
}

/// 数量校验：0..=1_000_000。
fn validate_qty(q: i64) -> Result<i64, AppError> {
    if (0..=1_000_000).contains(&q) {
        Ok(q)
    } else {
        Err(AppError::bad_request(
            "INVALID_QTY",
            "数量必须在 0 到 1000000 之间",
        ))
    }
}

/// 数量 = 位号数量（位号为空时按 1 处理），用于不允许手填数量的 0.3.0 语义。
fn qty_from_designators(designators: &str) -> i64 {
    let n = count_designators(designators) as i64;
    if n <= 0 {
        1
    } else {
        n
    }
}

async fn ensure_part_exists(conn: &mut PgConnection, id: i64) -> Result<(), AppError> {
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM parts WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    if found.is_none() {
        return Err(AppError::not_found_code(
            "PART_NOT_FOUND",
            format!("物料不存在：{id}"),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 合并规则辅助（复用 domain::designator）
// ---------------------------------------------------------------------------

/// 位号合并：两个位号串分别解析后合并、自然排序、去重，英文逗号连接。
pub fn merge_designators(a: &str, b: &str) -> String {
    let mut list = parse_designators(a);
    list.extend(parse_designators(b));
    list.sort_by(|x, y| natural_cmp(x, y));
    list.dedup();
    list.join(",")
}

/// 备注合并：按 `；` / `;` 拆段、trim、非空去重（保持先后顺序），以 `；` 拼接。
pub fn merge_notes(a: &str, b: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for src in [a, b] {
        for seg in src.split(['；', ';']) {
            let t = seg.trim();
            if !t.is_empty() && !out.iter().any(|x| x == t) {
                out.push(t.to_string());
            }
        }
    }
    out.join("；")
}

// ---------------------------------------------------------------------------
// 读取
// ---------------------------------------------------------------------------

/// 读取单行 bom_items（不校验工程归属）。
async fn load_item_row(
    conn: &mut PgConnection,
    item_id: i64,
) -> Result<Option<BomItemRow>, AppError> {
    let sql = format!("SELECT {BOM_ITEM_COLUMNS} FROM bom_items WHERE id = $1");
    let row: Option<BomItemRow> = sqlx::query_as(&sql)
        .bind(item_id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row)
}

/// 读取属于指定工程的 bom_items 行；不属于该工程时返回 None。
async fn load_item_row_for_project(
    conn: &mut PgConnection,
    project_id: i64,
    item_id: i64,
) -> Result<Option<BomItemRow>, AppError> {
    let sql = format!(
        "SELECT {BOM_ITEM_COLUMNS} FROM bom_items WHERE id = $1 AND project_id = $2"
    );
    let row: Option<BomItemRow> = sqlx::query_as(&sql)
        .bind(item_id)
        .bind(project_id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row)
}

/// 读取完整 BomItem（含完整 Part）。
pub async fn load_bom_item(
    conn: &mut PgConnection,
    item_id: i64,
) -> Result<Option<BomItem>, AppError> {
    let Some(row) = load_item_row(conn, item_id).await? else {
        return Ok(None);
    };
    let part = crate::repo::parts::load_part(conn, row.part_id)
        .await?
        .ok_or_else(|| {
            AppError::internal(
                "load bom item part",
                format!("part {} referenced by item {item_id} missing", row.part_id),
            )
        })?;
    Ok(Some(row.into_api(part)))
}

/// 读取属于指定工程的完整 BomItem（含完整 Part）；不存在或不属于该工程返回 None。
pub async fn load_bom_item_for_project(
    conn: &mut PgConnection,
    project_id: i64,
    item_id: i64,
) -> Result<Option<BomItem>, AppError> {
    let Some(row) = load_item_row_for_project(conn, project_id, item_id).await? else {
        return Ok(None);
    };
    let part = crate::repo::parts::load_part(conn, row.part_id)
        .await?
        .ok_or_else(|| {
            AppError::internal(
                "load bom item part",
                format!("part {} referenced by item {item_id} missing", row.part_id),
            )
        })?;
    Ok(Some(row.into_api(part)))
}

// ---------------------------------------------------------------------------
// 新增（同工程同物料合并）
// ---------------------------------------------------------------------------

/// 在事务内新增 BOM 行；若同工程已有相同 part_id 的行则合并：
/// - designators 合并去重自然排序；
/// - qty 相加；
/// - note 非空去重后以 `；` 拼接；
/// - assembly / confirm_status 保留已有非空值，为空则取新值。
///
/// 返回 `(item_id, merged)`；不自行提交事务，也不刷新 project.updated_at。
pub async fn add_or_merge_item(
    conn: &mut PgConnection,
    project_id: i64,
    part_id: i64,
    designators: &str,
    qty: i64,
    note: &str,
    assembly: &str,
    confirm_status: &str,
) -> Result<(i64, bool), AppError> {
    let designators = normalize_designators(designators);
    let sql = format!(
        "SELECT {BOM_ITEM_COLUMNS} FROM bom_items WHERE project_id = $1 AND part_id = $2 \
         ORDER BY id ASC LIMIT 1"
    );
    let existing: Option<BomItemRow> = sqlx::query_as(&sql)
        .bind(project_id)
        .bind(part_id)
        .fetch_optional(&mut *conn)
        .await?;

    let now = now_iso();
    if let Some(row) = existing {
        let merged_designators = merge_designators(&row.designators, &designators);
        // 0.3.0：数量由位号数决定；只有位号都为空时才回退到相加。
        let merged_qty = if count_designators(&merged_designators) > 0 {
            qty_from_designators(&merged_designators)
        } else {
            row.qty + qty
        };
        let merged_note = merge_notes(&row.note, note);
        let merged_assembly = if row.assembly.is_empty() {
            assembly.to_string()
        } else {
            row.assembly.clone()
        };
        let merged_confirm = if row.confirm_status.is_empty() {
            confirm_status.to_string()
        } else {
            row.confirm_status.clone()
        };
        sqlx::query(
            "UPDATE bom_items SET designators = $1, qty = $2, note = $3, assembly = $4, \
             confirm_status = $5, updated_at = $6 WHERE id = $7",
        )
        .bind(&merged_designators)
        .bind(merged_qty)
        .bind(&merged_note)
        .bind(&merged_assembly)
        .bind(&merged_confirm)
        .bind(&now)
        .bind(row.id)
        .execute(&mut *conn)
        .await?;
        Ok((row.id, true))
    } else {
        // 0.3.0：新建行同样以位号数为准；无位号时保留传入的 qty（至少 1）。
        let effective_qty = if count_designators(&designators) > 0 {
            qty_from_designators(&designators)
        } else {
            qty.max(1)
        };
        let res = sqlx::query_scalar::<_, i64>(
            "INSERT INTO bom_items (project_id, part_id, designators, qty, note, assembly, \
             confirm_status, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
        )
        .bind(project_id)
        .bind(part_id)
        .bind(&designators)
        .bind(effective_qty)
        .bind(note)
        .bind(assembly)
        .bind(confirm_status)
        .bind(&now)
        .bind(&now)
        .fetch_one(&mut *conn)
        .await?;
        Ok((res, false))
    }
}

/// POST /api/projects/{id}/items。
pub async fn add_item(
    pool: &PgPool,
    project_id: i64,
    input: &BomItemCreate,
) -> Result<BomItem, AppError> {
    let mut tx = pool.begin().await?;
    projects::ensure_project_exists(&mut tx, project_id).await?;
    ensure_manual(&mut tx, project_id).await?;

    // part_id 或 new_part 二选一
    let part_id = match (&input.part_id, &input.new_part) {
        (Some(pid), None) => {
            ensure_part_exists(&mut tx, *pid).await?;
            *pid
        }
        (None, Some(new_part)) => {
            crate::repo::parts::find_or_create_part(&mut tx, new_part).await?.0
        }
        (Some(_), Some(_)) => return Err(part_conflict_error()),
        (None, None) => return Err(part_required_error()),
    };

    let designators = normalize_designators(input.designators.as_deref().unwrap_or(""));
    // 0.3.0：数量不再手填，始终由位号数决定；保留 input.qty 字段只为兼容旧客户端（忽略）。
    let _ = input.qty;
    let qty = qty_from_designators(&designators);
    let note = input.note.as_deref().map(str::trim).unwrap_or("");
    let assembly = input.assembly.as_deref().map(str::trim).unwrap_or("");
    let confirm_status = input.confirm_status.as_deref().map(str::trim).unwrap_or("");

    let (item_id, _merged) = add_or_merge_item(
        &mut tx,
        project_id,
        part_id,
        &designators,
        qty,
        note,
        assembly,
        confirm_status,
    )
    .await?;
    projects::touch_project(&mut tx, project_id).await?;
    tx.commit().await?;

    let mut conn = pool.acquire().await?;
    load_bom_item(&mut conn, item_id)
        .await?
        .ok_or_else(|| AppError::internal("load bom item after add", format!("item {item_id}")))
}

// ---------------------------------------------------------------------------
// 修改
// ---------------------------------------------------------------------------

/// PATCH /api/projects/{id}/items/{item_id}。
///
/// - 仅修改传入字段（None=不变；空串=清空文本字段）；qty 校验 0..=1_000_000；
/// - 替换物料（part_id 或 new_part 二选一）：
///   - merge 缺省 true：若同工程存在另一行同 part_id（排除当前行），把当前行（含本次字段修改）
///     的 designators/qty/note 合并进那一行、删除当前行，返回合并后的 BomItem；
///   - 否则仅把当前行 part_id 改成新物料。
pub async fn patch_item(
    pool: &PgPool,
    project_id: i64,
    item_id: i64,
    input: &BomItemPatch,
) -> Result<BomItem, AppError> {
    let mut tx = pool.begin().await?;
    projects::ensure_project_exists(&mut tx, project_id).await?;
    ensure_manual(&mut tx, project_id).await?;
    let current = load_item_row_for_project(&mut tx, project_id, item_id)
        .await?
        .ok_or_else(|| item_not_found(item_id))?;

    // 替换物料的解析（二选一）
    let target: Option<i64> = match (&input.part_id, &input.new_part) {
        (Some(_), Some(_)) => return Err(part_conflict_error()),
        (Some(pid), None) => {
            ensure_part_exists(&mut tx, *pid).await?;
            Some(*pid)
        }
        (None, Some(new_part)) => {
            let (pid, _) = crate::repo::parts::find_or_create_part(&mut tx, new_part).await?;
            Some(pid)
        }
        (None, None) => None,
    };

    // 当前行的字段修改（None=不变，空串=清空）
    let mut designators = current.designators.clone();
    if let Some(d) = &input.designators {
        designators = normalize_designators(d);
    }
    // 0.3.0：数量由位号数决定；传了 designators 时按新位号重算（忽略手填 qty），
    // 只改其他字段时保持原数量。
    let mut qty = current.qty;
    if let Some(d) = &input.designators {
        let normalized = normalize_designators(d);
        if count_designators(&normalized) > 0 {
            qty = qty_from_designators(&normalized);
        }
    }
    if let Some(q) = input.qty {
        // 兼容旧客户端：手动 qty 仅在“没有位号”的行上仍然生效
        if count_designators(&designators) == 0 {
            qty = validate_qty(q)?;
        }
    }
    let mut note = current.note.clone();
    if let Some(n) = &input.note {
        note = n.trim().to_string();
    }
    let mut assembly = current.assembly.clone();
    if let Some(a) = &input.assembly {
        assembly = a.trim().to_string();
    }
    let mut confirm_status = current.confirm_status.clone();
    if let Some(c) = &input.confirm_status {
        confirm_status = c.trim().to_string();
    }

    let merge = input.merge.unwrap_or(true);
    let now = now_iso();

    if let Some(target_part_id) = target {
        if merge {
            // 同工程中另有一行同 part_id（排除当前行）→ 合并进那一行并删除当前行
            let sql = format!(
                "SELECT {BOM_ITEM_COLUMNS} FROM bom_items \
                 WHERE project_id = $1 AND part_id = $2 AND id <> $3 ORDER BY id ASC LIMIT 1"
            );
            let other: Option<BomItemRow> = sqlx::query_as(&sql)
                .bind(project_id)
                .bind(target_part_id)
                .bind(item_id)
                .fetch_optional(&mut *tx)
                .await?;
            if let Some(other) = other {
                let merged_designators = merge_designators(&other.designators, &designators);
                let merged_qty = if count_designators(&merged_designators) > 0 {
                    qty_from_designators(&merged_designators)
                } else {
                    other.qty + qty
                };
                let merged_note = merge_notes(&other.note, &note);
                let merged_assembly = if other.assembly.is_empty() {
                    assembly
                } else {
                    other.assembly.clone()
                };
                let merged_confirm = if other.confirm_status.is_empty() {
                    confirm_status
                } else {
                    other.confirm_status.clone()
                };
                sqlx::query(
                    "UPDATE bom_items SET designators = $1, qty = $2, note = $3, assembly = $4, \
                     confirm_status = $5, updated_at = $6 WHERE id = $7",
                )
                .bind(&merged_designators)
                .bind(merged_qty)
                .bind(&merged_note)
                .bind(&merged_assembly)
                .bind(&merged_confirm)
                .bind(&now)
                .bind(other.id)
                .execute(&mut *tx)
                .await?;
                sqlx::query("DELETE FROM bom_items WHERE id = $1")
                    .bind(item_id)
                    .execute(&mut *tx)
                    .await?;
                projects::touch_project(&mut tx, project_id).await?;
                tx.commit().await?;
                let mut conn = pool.acquire().await?;
                return load_bom_item(&mut conn, other.id).await?.ok_or_else(|| {
                    AppError::internal(
                        "load merged bom item",
                        format!("item {} missing after merge", other.id),
                    )
                });
            }
        }
        // 仅改当前行 part_id
        sqlx::query(
            "UPDATE bom_items SET part_id = $1, designators = $2, qty = $3, note = $4, assembly = $5, \
             confirm_status = $6, updated_at = $7 WHERE id = $8",
        )
        .bind(target_part_id)
        .bind(&designators)
        .bind(qty)
        .bind(&note)
        .bind(&assembly)
        .bind(&confirm_status)
        .bind(&now)
        .bind(item_id)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            "UPDATE bom_items SET designators = $1, qty = $2, note = $3, assembly = $4, \
             confirm_status = $5, updated_at = $6 WHERE id = $7",
        )
        .bind(&designators)
        .bind(qty)
        .bind(&note)
        .bind(&assembly)
        .bind(&confirm_status)
        .bind(&now)
        .bind(item_id)
        .execute(&mut *tx)
        .await?;
    }

    projects::touch_project(&mut tx, project_id).await?;
    tx.commit().await?;
    let mut conn = pool.acquire().await?;
    load_bom_item(&mut conn, item_id)
        .await?
        .ok_or_else(|| AppError::internal("load bom item after patch", format!("item {item_id}")))
}

// ---------------------------------------------------------------------------
// 删除
// ---------------------------------------------------------------------------

/// DELETE /api/projects/{id}/items/{item_id}：删除行并刷新工程 updated_at。
pub async fn delete_item(pool: &PgPool, project_id: i64, item_id: i64) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    projects::ensure_project_exists(&mut tx, project_id).await?;
    ensure_manual(&mut tx, project_id).await?;
    let row = load_item_row_for_project(&mut tx, project_id, item_id)
        .await?
        .ok_or_else(|| item_not_found(item_id))?;
    sqlx::query("DELETE FROM bom_items WHERE id = $1")
        .bind(row.id)
        .execute(&mut *tx)
        .await?;
    projects::touch_project(&mut tx, project_id).await?;
    tx.commit().await?;
    Ok(())
}
