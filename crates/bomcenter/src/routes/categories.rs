//! 分类路由：GET/POST /categories，PATCH/DELETE /categories/{id}。

use crate::api_types::{Category, CategoryCreate, CategoryPatch};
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
        .route("/categories", get(list_categories).post(create_category))
        .route(
            "/categories/{id}",
            patch(update_category).delete(delete_category),
        )
}

async fn list_categories(
    State(state): State<AppState>,
) -> Result<Json<Vec<Category>>, AppError> {
    let mut conn = state.db.acquire().await?;
    let list = repo::categories::list_categories(&mut conn).await?;
    Ok(Json(list))
}

async fn create_category(
    State(state): State<AppState>,
    payload: Result<Json<CategoryCreate>, JsonRejection>,
) -> Result<(StatusCode, Json<Category>), AppError> {
    let input = parse_json(payload)?;
    let cat = repo::categories::create_category(&state.db, &input).await?;
    Ok((StatusCode::CREATED, Json(cat)))
}

async fn update_category(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<CategoryPatch>, JsonRejection>,
) -> Result<Json<Category>, AppError> {
    let id = repo::query::parse_path_id(&id, "分类")?;
    let input = parse_json(payload)?;
    let cat = repo::categories::update_category(&state.db, id, &input).await?;
    Ok(Json(cat))
}

async fn delete_category(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, AppError> {
    let id = repo::query::parse_path_id(&id, "分类")?;
    repo::categories::delete_category(&state.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
