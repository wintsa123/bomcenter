//! 设置路由：GET/PATCH /settings、POST /settings/mcp-token/rotate、GET /settings/mcp-info。

use crate::api_types::{
    McpInfoResponse, SettingsPatch, SettingsResponse,
};
use crate::error::AppError;
use crate::mcp;
use crate::repo;
use crate::repo::query::parse_json;
use crate::state::AppState;
use axum::extract::rejection::JsonRejection;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/settings", get(get_settings).patch(patch_settings))
        .route("/settings/mcp-token/rotate", post(rotate_mcp_token))
        .route("/settings/model-cache/clear", post(clear_model_cache))
        .route("/settings/image-cache/clear", post(clear_image_cache))
        .route("/settings/mcp-info", get(mcp_info))
}

/// GET /api/settings：站点名称、MCP 开关与令牌、版本、MCP 端点路径。
async fn get_settings(State(state): State<AppState>) -> Result<Json<SettingsResponse>, AppError> {
    let resp = repo::settings::load_settings(&state.db, &state.cfg.version).await?;
    Ok(Json(resp))
}

/// PATCH /api/settings：`{site_name?, mcp_enabled?}`。
async fn patch_settings(
    State(state): State<AppState>,
    payload: Result<Json<SettingsPatch>, JsonRejection>,
) -> Result<Json<SettingsResponse>, AppError> {
    let patch = parse_json(payload)?;
    let resp = repo::settings::patch_settings(&state.db, &state.cfg.version, &patch).await?;
    Ok(Json(resp))
}

/// POST /api/settings/mcp-token/rotate：生成新的 MCP 令牌（旧令牌立即失效）。
async fn rotate_mcp_token(
    State(state): State<AppState>,
) -> Result<Json<SettingsResponse>, AppError> {
    let resp = repo::settings::rotate_mcp_token(&state.db, &state.cfg.version).await?;
    Ok(Json(resp))
}

/// GET /api/settings/mcp-info：MCP 端点元信息与工具清单（供设置页渲染样例）。
async fn mcp_info(State(state): State<AppState>) -> Result<Json<McpInfoResponse>, AppError> {
    let (enabled, _token) = repo::settings::mcp_config(&state.db).await?;
    Ok(Json(McpInfoResponse {
        enabled,
        endpoint_path: repo::settings::MCP_ENDPOINT_PATH.to_string(),
        protocol_version: mcp::PROTOCOL_VERSION.to_string(),
        server_name: mcp::SERVER_NAME.to_string(),
        server_version: state.cfg.version.clone(),
        tools: mcp::tools::tool_infos(),
    }))
}

#[derive(serde::Deserialize)]
struct CacheCutoff {
    older_than_days: u32,
}

async fn clear_image_cache(
    State(state): State<AppState>,
    payload: Result<Json<CacheCutoff>, JsonRejection>,
) -> Result<Json<serde_json::Value>, AppError> {
    let days = parse_json(payload)?.older_than_days;
    if days > 36500 {
        return Err(AppError::bad_request("INVALID_DAYS", "天数应为 0 至 36500"));
    }
    let removed = sqlx::query(
        "DELETE FROM part_images WHERE source = 'jlc' AND status = 'ok' AND
         ($1::int = 0 OR checked_at::timestamptz < now() - $1::int * interval '1 day')"
    ).bind(days as i32).execute(&state.db).await?.rows_affected();
    if let Some(dir) = &state.cfg.image_cache_dir {
        clear_downloads(dir, days, crate::repo::images::is_cache_file)
            .await.map_err(|e| AppError::internal("清理图片缓存", e))?;
    }
    Ok(Json(serde_json::json!({"removed": removed})))
}

async fn clear_model_cache(
    State(state): State<AppState>,
    payload: Result<Json<CacheCutoff>, JsonRejection>,
) -> Result<Json<serde_json::Value>, AppError> {
    let days = parse_json(payload)?.older_than_days;
    if days > 36500 {
        return Err(AppError::bad_request("INVALID_DAYS", "天数应为 0 至 36500"));
    }
    let removed = clear_models(&state.cfg.model_cache_dir, days)
        .await.map_err(|e| AppError::internal("清理模型缓存", e))?;
    Ok(Json(serde_json::json!({"removed": removed})))
}

async fn clear_models(dir: &std::path::Path, days: u32) -> std::io::Result<usize> {
    clear_downloads(dir, days, |name| name.strip_suffix(".obj").is_some_and(crate::repo::resources::is_code)
            || (name.starts_with("kicad-") && name.contains(".3dshapes-") && name.ends_with(".step"))).await
}

async fn clear_downloads(dir: &std::path::Path, days: u32, downloaded: impl Fn(&str) -> bool) -> std::io::Result<usize> {
    use std::time::{Duration,SystemTime};
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(e) if e.kind()==std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let cutoff = SystemTime::now() - Duration::from_secs(u64::from(days)*86400);
    let mut count = 0;
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        let Some(name)=name.to_str() else {continue};
        if !downloaded(name) || !entry.file_type().await?.is_file() {continue}
        if days == 0 || entry.metadata().await?.modified()? < cutoff {
            match tokio::fs::remove_file(entry.path()).await {
                Ok(()) => count += 1,
                Err(e) if e.kind()==std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
    }
    Ok(count)
}

#[tokio::test]
async fn clear_downloaded_models_only() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["C123.obj", "4.json", "test.obj","kicad-R.3dshapes-R.step"] {
        std::fs::write(dir.path().join(name), b"data").unwrap();
    }
    assert_eq!(clear_models(dir.path(),30).await.unwrap(),0);
    assert_eq!(clear_models(dir.path(),0).await.unwrap(),2);
    assert!(dir.path().join("4.json").exists() && dir.path().join("test.obj").exists());
}
