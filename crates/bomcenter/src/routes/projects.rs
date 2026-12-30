//! 工程路由：GET/POST /projects，GET/PATCH/DELETE /projects/{id}。

use crate::api_types::{ProjectCreate, ProjectDetail, ProjectPatch, ProjectSummary};
use crate::error::AppError;
use crate::repo;
use crate::repo::query::parse_json;
use crate::state::AppState;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/projects", get(list_projects).post(create_project))
        .route(
            "/projects/{id}",
            get(get_project).patch(update_project).delete(delete_project),
        )
}

/// GET /api/projects：按 updated_at desc, id desc 返回 JSON 数组。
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
