use crate::api_types::HealthResponse;
use crate::state::AppState;
use crate::util::now_iso;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};

pub fn router() -> Router<AppState> {
    Router::new().route("/health", get(health))
}

pub async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: state.cfg.version.clone(),
        time: now_iso(),
    })
}
