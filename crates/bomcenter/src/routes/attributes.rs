//! 属性定义路由：GET/POST /attributes，PATCH/DELETE /attributes/{id}。

use crate::api_types::{AttributeCreate, AttributeDef, AttributePatch};
use crate::error::AppError;
use crate::repo;
use crate::repo::query::parse_json;
use crate::state::AppState;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch};
use axum::{Json, Router};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/attributes", get(list_attributes).post(create_attribute))
        .route(
            "/attributes/{id}",
            patch(update_attribute).delete(delete_attribute),
        )
}

async fn list_attributes(
    State(state): State<AppState>,
) -> Result<Json<Vec<AttributeDef>>, AppError> {
    let mut conn = state.db.acquire().await?;
    let list = repo::attributes::list_attributes(&mut conn).await?;
    Ok(Json(list))
}

async fn create_attribute(
    State(state): State<AppState>,
    payload: Result<Json<AttributeCreate>, JsonRejection>,
) -> Result<(StatusCode, Json<AttributeDef>), AppError> {
    let input = parse_json(payload)?;
    let def = repo::attributes::create_attribute(&state.db, &input).await?;
    Ok((StatusCode::CREATED, Json(def)))
}

async fn update_attribute(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<AttributePatch>, JsonRejection>,
) -> Result<Json<AttributeDef>, AppError> {
    let id = repo::query::parse_path_id(&id, "属性")?;
    let input = parse_json(payload)?;
    let def = repo::attributes::update_attribute(&state.db, id, &input).await?;
    Ok(Json(def))
}

async fn delete_attribute(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, AppError> {
    let id = repo::query::parse_path_id(&id, "属性")?;
    repo::attributes::delete_attribute(&state.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
