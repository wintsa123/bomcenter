//! 前端静态资源服务（开发时读 web/dist，Docker 读镜像内的 /app/www）。

use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use percent_encoding::percent_decode_str;
use std::path::PathBuf;

fn mime_for(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn sanitize(rel: &str) -> Option<PathBuf> {
    let decoded = percent_decode_str(rel).decode_utf8().ok()?;
    if decoded.contains('\0') || decoded.contains('\\') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in decoded.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

async fn read_asset(state: &AppState, rel: &str) -> Option<Vec<u8>> {
    let safe = sanitize(rel)?;
    let path = state.cfg.web_dir.join(&safe);
    tokio::fs::read(&path).await.ok()
}

async fn serve_web(state: &AppState, rel: &str, allow_spa_fallback: bool) -> Response {
    let is_asset = rel.starts_with("assets/");
    if let Some(bytes) = read_asset(state, rel).await {
        let ct = mime_for(rel);
        let cache = if is_asset {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, ct),
                (header::CACHE_CONTROL, cache),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        )
            .into_response();
    }
    if allow_spa_fallback && !is_asset {
        if let Some(bytes) = read_asset(state, "index.html").await {
            return (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                    (header::CACHE_CONTROL, "no-cache"),
                ],
                bytes,
            )
                .into_response();
        }
    }
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "404 Not Found",
    )
        .into_response()
}

pub async fn serve_index(State(state): State<AppState>) -> Response {
    match read_asset(&state, "index.html").await {
        Some(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            bytes,
        )
            .into_response(),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "前端资源未构建或目录不存在（BOM_WEB_DIR）。请先执行前端构建。",
        )
            .into_response(),
    }
}

pub async fn serve_static(State(state): State<AppState>, Path(path): Path<String>) -> Response {
    if path == "api" || path.starts_with("api/") {
        let body = serde_json::json!({"error":{"code":"NOT_FOUND","message":"接口不存在"}});
        return (StatusCode::NOT_FOUND, axum::Json(body)).into_response();
    }
    serve_web(&state, &path, true).await
}
