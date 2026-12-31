//! API 路由装配。各业务模块提供 `router() -> Router<AppState>`。
mod auth;

pub mod assets;
pub mod attributes;
pub mod categories;
pub mod export;
pub mod facets;
pub mod health;
pub mod import;
pub mod items;
pub mod mcp;
pub mod parts;
pub mod projects;
mod resources;
mod models;
pub mod settings;

use crate::api_types::{ApiError, ApiErrorBody};
use crate::state::AppState;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::{Json, Router};

async fn api_not_found() -> impl IntoResponse {
    let body = ApiErrorBody {
        error: ApiError {
            code: "NOT_FOUND".to_string(),
            message: "接口不存在".to_string(),
            details: None,
        },
    };
    (StatusCode::NOT_FOUND, Json(body))
}

pub fn api_router(state: AppState) -> Router<AppState> {
    Router::new()
        .merge(auth::private())
        .merge(categories::router())
        .merge(attributes::router())
        .merge(parts::router())
        .merge(resources::router())
        .merge(projects::router())
        .merge(items::router())
        .merge(facets::router())
        .merge(export::router())
        .merge(import::router())
        .merge(assets::router())
        .merge(settings::router())
        .route_layer(axum::middleware::from_fn_with_state(state,auth::guard))
        .merge(health::router())
        .merge(auth::public())
        .merge(mcp::router())
        .fallback(api_not_found)
}
