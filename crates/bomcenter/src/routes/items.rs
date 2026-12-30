//! 工程 BOM 行路由：POST /projects/{id}/items，PATCH/DELETE /projects/{id}/items/{item_id}。

use crate::api_types::{BomItem, BomItemCreate, BomItemPatch};
use crate::error::AppError;
use crate::repo;
use crate::repo::query::parse_json;
use crate::state::AppState;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::patch;
use axum::{Json, Router};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/projects/{id}/items", axum::routing::post(create_item))
        .route(
            "/projects/{id}/items/{item_id}",
            patch(update_item).delete(delete_item),
        )
}

async fn create_item(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    payload: Result<Json<BomItemCreate>, JsonRejection>,
) -> Result<Json<BomItem>, AppError> {
    let project_id = repo::query::parse_path_id(&project_id, "工程")?;
    let input = parse_json(payload)?;
    let item = repo::items::add_item(&state.db, project_id, &input).await?;
    Ok(Json(item))
}

async fn update_item(
    State(state): State<AppState>,
    Path((project_id, item_id)): Path<(String, String)>,
    payload: Result<Json<BomItemPatch>, JsonRejection>,
) -> Result<Json<BomItem>, AppError> {
    let project_id = repo::query::parse_path_id(&project_id, "工程")?;
    let item_id = repo::query::parse_path_id(&item_id, "BOM 行")?;
    let input = parse_json(payload)?;
    let item = repo::items::patch_item(&state.db, project_id, item_id, &input).await?;
    Ok(Json(item))
}

async fn delete_item(
    State(state): State<AppState>,
    Path((project_id, item_id)): Path<(String, String)>,
) -> Result<StatusCode, AppError> {
    let project_id = repo::query::parse_path_id(&project_id, "工程")?;
    let item_id = repo::query::parse_path_id(&item_id, "BOM 行")?;
    repo::items::delete_item(&state.db, project_id, item_id).await?;
    Ok(StatusCode::NO_CONTENT)
}
