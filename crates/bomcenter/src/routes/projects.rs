//! 工程路由：GET/POST /projects，GET/PATCH/DELETE /projects/{id}，
//! POST /projects/{id}/consume，POST /projects/{id}/unconsume。

use crate::api_types::{
    AddToLibraryRequest, AddToLibraryResponse, ConsumeRequest, ConsumeResponse, ProjectCreate,
    ProjectDetail, ProjectPatch, ProjectSummary, UnconsumeResponse,
};
use crate::error::AppError;
use crate::repo;
use crate::repo::query::parse_json;
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/projects", get(list_projects).post(create_project))
        .route("/projects/order", post(save_order))
        .route(
            "/projects/{id}",
            get(get_project)
                .patch(update_project)
                .delete(delete_project),
        )
        .route("/projects/{id}/consume", post(consume_project))
        .route("/projects/{id}/unconsume", post(unconsume_project))
        .route("/projects/{id}/models/{code}", get(super::models::get))
        .route("/projects/{id}/models", get(component_models))
        .route("/projects/{id}/board3d", get(get_board3d))
        .route(
            "/projects/{id}/parts/add-to-library",
            post(add_parts_to_library),
        )
}

/// GET /api/projects：按手动顺序，未排序的工程按更新时间倒序优先 返回 JSON 数组。
async fn list_projects(
    State(state): State<AppState>,
) -> Result<Json<Vec<ProjectSummary>>, AppError> {
    let mut conn = state.db.acquire().await?;
    let list = repo::projects::list_projects(&mut conn).await?;
    Ok(Json(list))
}

async fn create_project(
    State(state): State<AppState>,
    payload: Result<Json<ProjectCreate>, JsonRejection>,
) -> Result<(StatusCode, Json<ProjectSummary>), AppError> {
    let input = parse_json(payload)?;
    let summary = repo::projects::create_project(&state.db, &input).await?;
    Ok((StatusCode::CREATED, Json(summary)))
}

async fn get_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProjectDetail>, AppError> {
    let id = repo::query::parse_path_id(&id, "工程")?;
    let mut conn = state.db.acquire().await?;
    let detail = repo::projects::load_project_detail(&mut conn, id).await?;
    Ok(Json(detail))
}

async fn update_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<ProjectPatch>, JsonRejection>,
) -> Result<Json<ProjectSummary>, AppError> {
    let id = repo::query::parse_path_id(&id, "工程")?;
    let input = parse_json(payload)?;
    let summary = repo::projects::update_project(&state.db, id, &input).await?;
    Ok(Json(summary))
}

async fn delete_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, AppError> {
    let id = repo::query::parse_path_id(&id, "工程")?;
    repo::projects::delete_project(&state.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 解析可选 JSON 请求体（空 body 视为 `{}`）。
fn parse_optional_body<T: serde::de::DeserializeOwned + Default>(
    body: &Bytes,
) -> Result<T, AppError> {
    if body.is_empty() {
        return Ok(T::default());
    }
    serde_json::from_slice::<T>(body)
        .map_err(|e| AppError::bad_request("INVALID_JSON", format!("请求体不是合法的 JSON：{e}")))
}

/// POST /api/projects/{id}/consume：按 BOM 扣减库存。
///
/// 请求体 `{allow_negative?: bool, note?: string}`（可省略）；库存不足且未允许负库存时返回
/// 409 `INSUFFICIENT_STOCK`，`details.shortages` 列出每种缺料物料的缺口。
async fn consume_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<ConsumeResponse>, AppError> {
    let id = repo::query::parse_path_id(&id, "工程")?;
    let req: ConsumeRequest = parse_optional_body(&body)?;
    let resp = repo::stock::consume_project(&state.db, id, &req).await?;
    Ok(Json(resp))
}

/// POST /api/projects/{id}/unconsume：撤销最近一次装配扣减并恢复库存。
async fn unconsume_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<UnconsumeResponse>, AppError> {
    let id = repo::query::parse_path_id(&id, "工程")?;
    let resp = repo::stock::unconsume_project(&state.db, id).await?;
    Ok(Json(resp))
}

/// 本地 STEP 转换的封装库按工程隔离，缺省时前端使用参数化封装。
async fn component_models(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let id = repo::query::parse_path_id(&id, "工程")?;
    let mut conn = state.db.acquire().await?;
    repo::projects::ensure_project_exists(&mut conn, id).await?;
    drop(conn);
    let path = state.cfg.data_dir.join("models").join(format!("{id}.json"));
    match tokio::fs::read(path).await {
        Ok(bytes) => Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Ok(Json(serde_json::json!({})).into_response())
        }
        Err(err) => Err(AppError::internal("读取封装库", err)),
    }
}

/// GET /api/projects/{id}/board3d：返回工程 PCB 3D 模型（直接透传存储的 JSON）。
async fn get_board3d(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let id = repo::query::parse_path_id(&id, "工程")?;
    let json = repo::projects::load_board_model(&state.db, id).await?;
    let mut resp = Response::new(axum::body::Body::from(json));
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    Ok(resp.into_response())
}

/// POST /api/projects/{id}/parts/add-to-library：把工程 BOM 中未入库物料加入物料库。
async fn add_parts_to_library(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<AddToLibraryRequest>, JsonRejection>,
) -> Result<Json<AddToLibraryResponse>, AppError> {
    let id = repo::query::parse_path_id(&id, "工程")?;
    let input = parse_json(payload)?;
    let resp =
        repo::projects::add_parts_to_library(&state.db, id, &input.items, input.restock).await?;
    Ok(Json(resp))
}

async fn save_order(
    State(state): State<AppState>,
    Json(ids): Json<Vec<i64>>,
) -> Result<StatusCode, AppError> {
    let mut tx = state.db.begin().await?;
    let current: Vec<i64> = sqlx::query_scalar("SELECT id FROM projects ORDER BY id FOR UPDATE")
        .fetch_all(&mut *tx)
        .await?;
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    if sorted != current {
        return Err(AppError::conflict(
            "PROJECTS_CHANGED",
            "工程列表已变化，请刷新后重试",
        ));
    }
    sqlx::query("UPDATE projects p SET sort_order=s.pos FROM unnest($1::bigint[]) WITH ORDINALITY AS s(id,pos) WHERE p.id=s.id")
        .bind(ids).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
