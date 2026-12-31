//! BOM 配件库后端库：供二进制入口与集成测试共用。

pub mod api_types;
pub mod config;
pub mod db;
pub mod domain;
pub mod error;
pub mod healthcheck;
pub mod import;
pub mod mcp;
pub mod repo;
pub mod routes;
pub mod state;
pub mod static_files;
pub mod util;

use crate::state::AppState;
use axum::routing::get;
use axum::Router;

pub fn build_app(state: AppState) -> Router {
    let api = routes::api_router(state.clone());
    let full = Router::new()
        .nest("/api", api)
        .merge(routes::mcp::router())
        .route("/", get(static_files::serve_index))
        .route("/{*path}", get(static_files::serve_static))
        .with_state(state.clone());
    let base = state.cfg.base_path.clone();
    if base.is_empty() {
        return full;
    }
    let redirect_target = format!("{}/", base);
    Router::new()
        .route(
            &base,
            get(move || {
                let target = redirect_target.clone();
                async move { axum::response::Redirect::permanent(&target) }
            }),
        )
        .nest(&base, full.clone())
        .merge(full)
}
