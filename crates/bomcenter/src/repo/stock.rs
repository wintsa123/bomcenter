//! 库存流水、库存调整、工程装配扣减与撤销。
//!
//! 语义：
//! - `parts.stock_qty`：现有库存（手头实物数量），可被扣成负数（仅在 `allow_negative` 时）。
//! - 已占用（reserved）：所有 `status='active' AND stock_consumed=0` 工程的 BOM 用量合计；
//!   可用量 = 现有库存 − 已占用（可为负）。
//! - 装配扣减：按工程 BOM 全部行扣减 `stock_qty`，写 `consume` 流水（同一 `batch_id`），
//!   工程置 `stock_consumed=1`；撤销时按最近一次 consume 批次恢复并写 `unconsume` 流水。

use crate::api_types::{
    ConsumeRequest, ConsumeResponse, Part, StockMovement, StockMovementsResponse, StockShortage,
    StockUpdateRequest, UnconsumeResponse,
};
use crate::error::AppError;
use crate::repo::parts;
use crate::util::now_iso;
use serde_json::json;
use sqlx::{FromRow, PgConnection, PgPool};

/// 单颗物料库存允许的上限（防止误输入天文数字）。
pub const MAX_STOCK_QTY: i64 = 1_000_000_000;

#[derive(Debug, FromRow)]
struct MovementRow {
    id: i64,
    batch_id: String,
    part_id: i64,
    project_id: Option<i64>,
    project_name: Option<String>,
    delta: i64,
    kind: String,
    note: String,
    created_at: String,
}

/// 写一条库存流水（不自行开事务，由调用方在事务内调用）。
pub async fn write_movement(
    conn: &mut PgConnection,
    batch_id: &str,
    part_id: i64,
    project_id: Option<i64>,
    delta: i64,
    kind: &str,
    note: &str,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO stock_movements (batch_id, part_id, project_id, delta, kind, note, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(batch_id)
    .bind(part_id)
    .bind(project_id)
    .bind(delta)
    .bind(kind)
    .bind(note)
    .bind(now_iso())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

fn new_batch_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn invalid_stock_update(message: impl Into<String>) -> AppError {
    AppError::bad_request("INVALID_STOCK_UPDATE", message)
}

fn invalid_stock(message: impl Into<String>) -> AppError {
    AppError::bad_request("INVALID_STOCK", message)
}

async fn ensure_part_exists(conn: &mut PgConnection, part_id: i64) -> Result<(), AppError> {
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM parts WHERE id = $1")
        .bind(part_id)
        .fetch_optional(&mut *conn)
        .await?;
    if found.is_none() {
        return Err(AppError::not_found_code(
            "PART_NOT_FOUND",
            format!("物料不存在：{part_id}"),
        ));
    }
    Ok(())
}

/// GET /api/parts/{id}/stock-movements?limit=50：按 id 倒序返回最近流水。
pub async fn list_movements(
    pool: &PgPool,
    part_id: i64,
    limit: i64,
) -> Result<StockMovementsResponse, AppError> {
    let mut conn = pool.acquire().await?;
    ensure_part_exists(&mut conn, part_id).await?;
    let limit = limit.clamp(1, 200);
    let rows: Vec<MovementRow> = sqlx::query_as(
        "SELECT m.id, m.batch_id, m.part_id, m.project_id, pr.name AS project_name, m.delta, \
         m.kind, m.note, m.created_at \
         FROM stock_movements m LEFT JOIN projects pr ON pr.id = m.project_id \
         WHERE m.part_id = $1 ORDER BY m.id DESC LIMIT $2",
    )
    .bind(part_id)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    Ok(StockMovementsResponse {
        items: rows
            .into_iter()
            .map(|r| StockMovement {
                id: r.id,
                batch_id: r.batch_id,
                part_id: r.part_id,
                project_id: r.project_id,
                project_name: r.project_name,
                delta: r.delta,
                kind: r.kind,
                note: r.note,
                created_at: r.created_at,
            })
            .collect(),
    })
}

/// PUT /api/parts/{id}/stock：`qty`（设为绝对值）与 `delta`（增减量）二选一。
///
/// - `qty` 必须 >= 0；写入 `set` 流水（差值为 0 时不写）；
/// - `delta` 不得为 0；结果 < 0 时返回 400 `INSUFFICIENT_STOCK`（禁止把库存调成负数）；
///   写入 `adjust` 流水。
pub async fn update_stock(
    pool: &PgPool,
    part_id: i64,
    req: &StockUpdateRequest,
) -> Result<Part, AppError> {
    let note = req.note.as_deref().map(str::trim).unwrap_or("").to_string();
    let (new_qty, delta, kind) = match (req.qty, req.delta) {
        (Some(q), None) => {
            if !(0..=MAX_STOCK_QTY).contains(&q) {
                return Err(invalid_stock(format!(
                    "库存数量必须在 0 到 {MAX_STOCK_QTY} 之间"
                )));
            }
            (q, None, "set")
        }
        (None, Some(d)) => {
            if d == 0 {
                return Err(invalid_stock_update("增减量 delta 不能为 0"));
            }
            if !(-MAX_STOCK_QTY..=MAX_STOCK_QTY).contains(&d) {
                return Err(invalid_stock(format!(
                    "增减量必须在 -{MAX_STOCK_QTY} 到 {MAX_STOCK_QTY} 之间"
                )));
            }
            (0, Some(d), "adjust")
        }
        (Some(_), Some(_)) => {
            return Err(invalid_stock_update(
                "qty 与 delta 只能提供一个（qty=设为绝对值，delta=增减量）",
            ))
        }
        (None, None) => {
            return Err(invalid_stock_update(
                "必须提供 qty（设为绝对值）或 delta（增减量）之一",
            ))
        }
    };

    let mut tx = pool.begin().await?;
    let current: Option<i64> = sqlx::query_scalar("SELECT stock_qty FROM parts WHERE id = $1 FOR UPDATE")
        .bind(part_id)
        .fetch_optional(&mut *tx)
        .await?;
    let Some(old) = current else {
        return Err(AppError::not_found_code(
            "PART_NOT_FOUND",
            format!("物料不存在：{part_id}"),
        ));
    };

    let (final_qty, applied_delta) = match delta {
        Some(d) => {
            let next = old.checked_add(d).ok_or_else(|| invalid_stock("库存数量溢出"))?;
            if next < 0 {
                return Err(invalid_stock(format!(
                    "库存不足：现有 {old}，无法减少 {}（不能把库存调成负数）",
                    -d
                ))
                .with_details(json!({ "stock_qty": old, "delta": d })));
            }
            (next, d)
        }
        None => (new_qty, new_qty - old),
    };

    let now = now_iso();
    sqlx::query("UPDATE parts SET stock_qty = $1, updated_at = $2 WHERE id = $3")
        .bind(final_qty)
        .bind(&now)
        .bind(part_id)
        .execute(&mut *tx)
        .await?;

    if applied_delta != 0 {
        let batch_id = new_batch_id();
        write_movement(
            &mut tx,
            &batch_id,
            part_id,
            None,
            applied_delta,
            kind,
            &note,
        )
        .await?;
    }
    tx.commit().await?;

    let mut conn = pool.acquire().await?;
    parts::load_part(&mut conn, part_id)
        .await?
        .ok_or_else(|| AppError::internal("load part after stock update", format!("part {part_id}")))
}

/// 装配扣减的一行计划。
struct ConsumeLine {
    part_id: i64,
    qty: i64,
}

/// POST /api/projects/{id}/consume：按 BOM 全部行扣减库存。
///
/// - 工程必须 `active` 且未扣减；
/// - 库存不足且 `allow_negative=false` → 409 `INSUFFICIENT_STOCK`，`details.shortages` 列出缺口，
///   整个事务回滚（不部分扣减）；
/// - `allow_negative=true` 时可把库存扣成负数，返回的 `shortages` 记录实际缺口。
pub async fn consume_project(
    pool: &PgPool,
    project_id: i64,
    req: &ConsumeRequest,
) -> Result<ConsumeResponse, AppError> {
    let allow_negative = req.allow_negative.unwrap_or(false);
    let note = req.note.as_deref().map(str::trim).unwrap_or("").to_string();

    let mut tx = pool.begin().await?;
    let row: Option<i64> =
        sqlx::query_scalar("SELECT stock_consumed FROM projects WHERE id = $1 FOR UPDATE")
            .bind(project_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(consumed) = row else {
        return Err(AppError::not_found_code(
            "PROJECT_NOT_FOUND",
            format!("工程不存在：{project_id}"),
        ));
    };
    if consumed != 0 {
        return Err(AppError::conflict(
            "PROJECT_CONSUMED",
            "该工程已装配扣减库存；如需重新扣减，请先撤销扣减",
        ));
    }

    // 按物料聚合本工程用量（同一物料多行时合并扣减）。
    let line_rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT part_id, SUM(qty)::bigint AS qty FROM bom_items WHERE project_id = $1 \
         GROUP BY part_id ORDER BY part_id ASC",
    )
    .bind(project_id)
    .fetch_all(&mut *tx)
    .await?;
    if line_rows.is_empty() {
        return Err(AppError::bad_request(
            "EMPTY_BOM",
            "工程 BOM 为空，没有可扣减的物料",
        ));
    }

    let mut lines: Vec<ConsumeLine> = Vec::with_capacity(line_rows.len());
    let mut shortages: Vec<StockShortage> = Vec::new();
    for (part_id, qty) in line_rows {
        let part_row: Option<(String, String, i64)> =
            sqlx::query_as("SELECT value, package, stock_qty FROM parts WHERE id = $1 FOR UPDATE")
                .bind(part_id)
                .fetch_optional(&mut *tx)
                .await?;
        let Some((value, package, stock_qty)) = part_row else {
            return Err(AppError::internal(
                "load part for consume",
                format!("part {part_id} referenced by project {project_id} missing"),
            ));
        };
        if stock_qty < qty {
            shortages.push(StockShortage {
                part_id,
                value,
                package,
                required: qty,
                stock_qty,
                shortage: qty - stock_qty,
            });
        }
        lines.push(ConsumeLine { part_id, qty });
    }

    if !allow_negative && !shortages.is_empty() {
        return Err(AppError::conflict(
            "INSUFFICIENT_STOCK",
            format!("库存不足：{} 种物料存在缺口", shortages.len()),
        )
        .with_details(json!({ "shortages": shortages })));
    }

    let batch_id = new_batch_id();
    let now = now_iso();
    let mut total_qty: i64 = 0;
    for line in &lines {
        total_qty += line.qty;
        sqlx::query("UPDATE parts SET stock_qty = stock_qty - $1, updated_at = $2 WHERE id = $3")
            .bind(line.qty)
            .bind(&now)
            .bind(line.part_id)
            .execute(&mut *tx)
            .await?;
        write_movement(
            &mut tx,
            &batch_id,
            line.part_id,
            Some(project_id),
            -line.qty,
            "consume",
            &note,
        )
        .await?;
    }
    sqlx::query(
        "UPDATE projects SET stock_consumed = 1, consumed_at = $1, updated_at = $2 WHERE id = $3",
    )
    .bind(&now)
    .bind(&now)
    .bind(project_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(ConsumeResponse {
        project_id,
        batch_id,
        consumed_at: now,
        lines: lines.len() as i64,
        total_qty,
        allow_negative,
        shortages,
    })
}

/// POST /api/projects/{id}/unconsume：按最近一次 consume 批次恢复库存。
pub async fn unconsume_project(
    pool: &PgPool,
    project_id: i64,
) -> Result<UnconsumeResponse, AppError> {
    let mut tx = pool.begin().await?;
    let row: Option<i64> =
        sqlx::query_scalar("SELECT stock_consumed FROM projects WHERE id = $1 FOR UPDATE")
            .bind(project_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(consumed) = row else {
        return Err(AppError::not_found_code(
            "PROJECT_NOT_FOUND",
            format!("工程不存在：{project_id}"),
        ));
    };
    if consumed == 0 {
        return Err(AppError::conflict(
            "PROJECT_NOT_CONSUMED",
            "该工程尚未装配扣减库存，无需撤销",
        ));
    }

    let batch: Option<String> = sqlx::query_scalar(
        "SELECT batch_id FROM stock_movements WHERE project_id = $1 AND kind = 'consume' \
         ORDER BY id DESC LIMIT 1",
    )
    .bind(project_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(batch_id) = batch else {
        return Err(AppError::conflict(
            "CONSUME_BATCH_NOT_FOUND",
            "未找到该工程的扣减流水，无法恢复库存",
        ));
    };

    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT part_id, delta FROM stock_movements WHERE batch_id = $1 AND kind = 'consume'",
    )
    .bind(&batch_id)
    .fetch_all(&mut *tx)
    .await?;

    let new_batch_id = new_batch_id();
    let now = now_iso();
    let mut restored_qty: i64 = 0;
    for (part_id, delta) in &rows {
        let restore = -*delta;
        if restore == 0 {
            continue;
        }
        sqlx::query("UPDATE parts SET stock_qty = stock_qty + $1, updated_at = $2 WHERE id = $3")
            .bind(restore)
            .bind(&now)
            .bind(part_id)
            .execute(&mut *tx)
            .await?;
        write_movement(
            &mut tx,
            &new_batch_id,
            *part_id,
            Some(project_id),
            restore,
            "unconsume",
            "撤销装配扣减",
        )
        .await?;
        restored_qty += restore;
    }

    sqlx::query(
        "UPDATE projects SET stock_consumed = 0, consumed_at = NULL, updated_at = $1 WHERE id = $2",
    )
    .bind(&now)
    .bind(project_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(UnconsumeResponse {
        project_id,
        restored_batch_id: Some(batch_id),
        new_batch_id,
        restored_lines: rows.len() as i64,
        restored_qty,
    })
}

#[derive(serde::Deserialize)]
pub struct Removal {
    id: i64,
    stock_qty: i64,
}

/// 乐观校验用户看到的实物数。任一行已变更时整批回滚，避免抹掉并发补货。
pub async fn remove_from_library(pool: &PgPool, mut rows: Vec<Removal>) -> Result<(), AppError> {
    if rows.is_empty() || rows.len() > 200 || rows.iter().any(|r| r.stock_qty <= 0) {
        return Err(AppError::bad_request("INVALID_SELECTION", "请选择 1 至 200 种有库存的物料"));
    }
    rows.sort_by_key(|r| r.id);
    let batch = uuid::Uuid::new_v4().to_string();
    let mut tx = pool.begin().await?;
    for row in rows {
        let changed = sqlx::query(
            "UPDATE parts SET stock_qty = 0, updated_at = $1
             WHERE id = $2 AND stock_qty = $3 AND in_library = 1",
        )
        .bind(now_iso())
        .bind(row.id)
        .bind(row.stock_qty)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() != 1 {
            return Err(AppError::conflict("STOCK_CHANGED", "库存已变化，未删除任何物料，请刷新后重新选择"));
        }
        write_movement(&mut tx, &batch, row.id, None, -row.stock_qty, "set", "物料库批量删除").await?;
    }
    tx.commit().await?;
    Ok(())
}
