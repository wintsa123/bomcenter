//! 工程图片资产路由：`GET /projects/{id}/assets/{asset_id}` 返回图片字节（inline）。

use crate::error::AppError;
use crate::repo;
use crate::repo::query::parse_path_id;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

pub fn router() -> Router<AppState> {
    Router::new().route("/projects/{id}/assets/{asset_id}", get(get_project_asset))
}

/// GET /api/projects/{id}/assets/{asset_id}：返回图片字节。
///
/// 响应头：`Content-Type` 为入库时的 MIME、`Cache-Control: private, max-age=3600`、
/// `Content-Disposition: inline`；不存在（或不属于该工程）返回 404 `ASSET_NOT_FOUND`。
async fn get_project_asset(
    State(state): State<AppState>,
    Path((id, asset_id)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let project_id = parse_path_id(&id, "工程")?;
    let asset_id = parse_path_id(&asset_id, "图片资产")?;
    let found = repo::assets::get_asset_bytes(&state.db, project_id, asset_id).await?;
    let Some((mime, _name, data)) = found else {
        return Err(AppError::not_found_code(
            "ASSET_NOT_FOUND",
            format!("图片资产不存在：{asset_id}"),
        ));
    };
    let content_type = HeaderValue::from_str(&mime)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    let mut resp = (StatusCode::OK, data).into_response();
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    headers.insert(header::CONTENT_TYPE, content_type);
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}
