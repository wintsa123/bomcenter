//! 工程图片资产（`project_assets` 表）的数据库访问。
//!
//! 图片字节存 BLOB；列表接口只返回元数据（`ProjectAssetMeta`），
//! 字节由 `GET /api/projects/{id}/assets/{asset_id}` 单独返回。

use crate::api_types::ProjectAssetMeta;
use crate::error::AppError;
use crate::util::now_iso;
use sqlx::{FromRow, PgConnection, PgPool};

/// 待写入的一张图片资产（来自导入暂存或测试）。
#[derive(Debug, Clone)]
pub struct NewAsset {
    /// schematic | pcb | panel | other
    pub kind: String,
    pub name: String,
    pub doc_uuid: String,
    pub mime: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub data: Vec<u8>,
}

#[derive(Debug, FromRow)]
struct AssetMetaRow {
    id: i64,
    project_id: i64,
    kind: String,
    name: String,
    doc_uuid: String,
    mime: String,
    width: Option<i64>,
    height: Option<i64>,
    byte_size: i64,
    created_at: String,
}

impl From<AssetMetaRow> for ProjectAssetMeta {
    fn from(r: AssetMetaRow) -> Self {
        ProjectAssetMeta {
            id: r.id,
            project_id: r.project_id,
            kind: r.kind,
            name: r.name,
            doc_uuid: r.doc_uuid,
            mime: r.mime,
            width: r.width,
            height: r.height,
            byte_size: r.byte_size,
            created_at: r.created_at,
        }
    }
}

/// 列出某工程的全部图片资产元数据（按 id 升序）。
pub async fn list_asset_meta(
    conn: &mut PgConnection,
    project_id: i64,
) -> Result<Vec<ProjectAssetMeta>, AppError> {
    let rows: Vec<AssetMetaRow> = sqlx::query_as(
        "SELECT id, project_id, kind, name, doc_uuid, mime, width, height, byte_size, created_at \
         FROM project_assets WHERE project_id = $1 ORDER BY id ASC",
    )
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().map(ProjectAssetMeta::from).collect())
}

/// 读取某张资产的字节；不属于该工程或不存在返回 None。
pub async fn get_asset_bytes(
    pool: &PgPool,
    project_id: i64,
    asset_id: i64,
) -> Result<Option<(String, String, Vec<u8>)>, AppError> {
    let mut conn = pool.acquire().await?;
    let row: Option<(String, String, Vec<u8>)> = sqlx::query_as(
        "SELECT mime, name, data FROM project_assets WHERE id = $1 AND project_id = $2",
    )
    .bind(asset_id)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row)
}

/// 写入一张资产（不自行提交事务）。
pub async fn insert_asset(
    conn: &mut PgConnection,
    project_id: i64,
    asset: &NewAsset,
) -> Result<i64, AppError> {
    let byte_size = asset.data.len() as i64;
    let res = sqlx::query_scalar::<_, i64>(
        "INSERT INTO project_assets (project_id, kind, name, doc_uuid, mime, width, height, \
         byte_size, data, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
    )
    .bind(project_id)
    .bind(&asset.kind)
    .bind(&asset.name)
    .bind(&asset.doc_uuid)
    .bind(&asset.mime)
    .bind(asset.width)
    .bind(asset.height)
    .bind(byte_size)
    .bind(&asset.data)
    .bind(now_iso())
    .fetch_one(&mut *conn)
    .await?;
    Ok(res)
}

/// 删除某工程的全部资产，返回删除条数。
pub async fn delete_assets_for_project(
    conn: &mut PgConnection,
    project_id: i64,
) -> Result<u64, AppError> {
    let res = sqlx::query("DELETE FROM project_assets WHERE project_id = $1")
        .bind(project_id)
        .execute(&mut *conn)
        .await?;
    Ok(res.rows_affected())
}

/// merge 模式：同一 doc_uuid 已存在则替换（先删后插），否则追加。
pub async fn upsert_asset_by_doc_uuid(
    conn: &mut PgConnection,
    project_id: i64,
    asset: &NewAsset,
) -> Result<(), AppError> {
    if !asset.doc_uuid.is_empty() {
        sqlx::query("DELETE FROM project_assets WHERE project_id = $1 AND doc_uuid = $2")
            .bind(project_id)
            .bind(&asset.doc_uuid)
            .execute(&mut *conn)
            .await?;
    }
    insert_asset(conn, project_id, asset).await?;
    Ok(())
}

/// 仅补齐历史工程中缺少的 PCB 图，保留已有图片与 BOM。
pub async fn repair_pcb_previews(pool: &PgPool) -> Result<usize, AppError> {
    let mut tx = pool.begin().await?;
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, board_model FROM projects WHERE source_type LIKE 'jlc%' AND board_model <> '' FOR UPDATE"
    ).fetch_all(&mut *tx).await?;
    let mut added = 0;
    for (id, json) in rows {
        let model = serde_json::from_str(&json).map_err(|e| AppError::internal("board_model", e))?;
        let assets = list_asset_meta(&mut tx, id).await?;
        let existing: Vec<_> = assets.iter().filter(|a| a.kind == "pcb")
            .map(|a| (a.doc_uuid.clone(), a.name.clone())).collect();
        let bytes = assets.iter().map(|a| a.byte_size as usize).sum();
        for a in crate::import::pcb_preview::missing(&model, &existing, bytes, assets.len()) {
            insert_asset(&mut tx, id, &NewAsset {
                kind: a.kind, name: a.name, doc_uuid: a.doc_uuid, mime: a.mime,
                width: a.width, height: a.height, data: a.data,
            }).await?;
            added += 1;
        }
    }
    tx.commit().await?;
    Ok(added)
}
