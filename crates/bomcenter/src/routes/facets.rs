//! Facets 路由：GET /facets。

use crate::api_types::FacetsResponse;
use crate::error::AppError;
use crate::repo;
use crate::state::AppState;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};

pub fn router() -> Router<AppState> {
    Router::new().route("/facets", get(get_facets))
}

async fn get_facets(State(state): State<AppState>) -> Result<Json<FacetsResponse>, AppError> {
    let mut conn = state.db.acquire().await?;
    let resp = repo::facets::build_facets(&mut conn).await?;
    Ok(Json(resp))
}
