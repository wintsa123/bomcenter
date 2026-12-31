//! 导入相关路由：`POST /import/preview`（multipart 上传或 JSON 切换预览）与
//! `POST /import/commit`（提交落库）。

use crate::api_types::{
    ImportCommitRequest, ImportCommitResponse, PreviewJsonRequest, PreviewResponse,
};
use crate::error::AppError;
use crate::import;
use crate::state::AppState;
use axum::body::to_bytes;
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Path, Request, State};
use axum::http::header::{self, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};

/// 仅对导入路由放宽请求体上限（64MB）；实际上传大小仍按 `cfg.max_upload_bytes` 校验。
const IMPORT_BODY_LIMIT: usize = 64 * 1024 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/import/preview", post(preview))
        .route("/import/library/rows", post(library_rows))
        .route("/import/library", post(library))
        .route("/import/commit", post(commit))
        .route("/import/preview-asset/{token}/{key}", get(preview_asset))
        .layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT))
}

fn header_str<'a>(req: &'a Request, name: axum::http::HeaderName) -> &'a str {
    req.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}

async fn preview(
    State(state): State<AppState>,
    req: Request,
) -> Result<Json<PreviewResponse>, AppError> {
    let content_type = header_str(&req, CONTENT_TYPE).to_ascii_lowercase();
    let max_upload = state.cfg.max_upload_bytes;

    if content_type.starts_with("multipart/form-data") {
        // Content-Length 预检：明显超限时直接 413，避免读取大请求体。
        if let Some(length) = header_str(&req, CONTENT_LENGTH)
            .trim()
            .parse::<u64>()
            .ok()
        {
            if length > max_upload as u64 {
                return Err(import::upload_too_large(&state.cfg));
            }
        }
        let mut multipart = Multipart::from_request(req, &state)
            .await
            .map_err(|e| AppError::bad_request("INVALID_REQUEST", format!("无法解析 multipart 请求：{e}")))?;
        let mut file_bytes: Option<Vec<u8>> = None;
        let mut file_name: Option<String> = None;
        let mut sheet: Option<String> = None;
        let mut header_row: Option<usize> = None;

        while let Some(mut field) = multipart
            .next_field()
            .await
            .map_err(|e| AppError::bad_request("INVALID_REQUEST", format!("读取 multipart 字段失败：{e}")))?
        {
            let name = field.name().unwrap_or("").to_string();
            match name.as_str() {
                "file" => {
                    let fname = field.file_name().map(|s| s.to_string());
                    let mut data: Vec<u8> = Vec::new();
                    while let Some(chunk) = field.chunk().await.map_err(|e| {
                        AppError::bad_request("INVALID_REQUEST", format!("读取上传文件失败：{e}"))
                    })? {
                        if data.len().saturating_add(chunk.len()) > max_upload {
                            return Err(import::upload_too_large(&state.cfg));
                        }
                        data.extend_from_slice(&chunk);
                    }
                    file_bytes = Some(data);
                    file_name = fname;
                }
                "sheet" => {
                    let text = field.text().await.map_err(|e| {
                        AppError::bad_request("INVALID_REQUEST", format!("读取 sheet 字段失败：{e}"))
                    })?;
                    let trimmed = text.trim().to_string();
                    if !trimmed.is_empty() {
                        sheet = Some(trimmed);
                    }
                }
                "header_row" => {
                    let text = field.text().await.map_err(|e| {
                        AppError::bad_request(
                            "INVALID_REQUEST",
                            format!("读取 header_row 字段失败：{e}"),
                        )
                    })?;
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        let parsed = trimmed.parse::<usize>().map_err(|_| {
                            AppError::bad_request(
                                "INVALID_HEADER_ROW",
                                format!("header_row“{trimmed}”不是合法的非负整数"),
                            )
                        })?;
                        header_row = Some(parsed);
                    }
                }
                _ => {
                    // 未知字段直接读取并忽略，避免解析器停留在未消费字段上。
                    let _ = field.bytes().await;
                }
            }
        }

        let bytes = file_bytes.ok_or_else(|| {
            AppError::bad_request("INVALID_FILE", "缺少上传文件字段 file")
        })?;
        if bytes.is_empty() {
            return Err(AppError::bad_request("INVALID_FILE", "上传文件为空"));
        }
        let response = import::preview_from_upload_bytes(
            &state.cfg,
            file_name.as_deref().unwrap_or(""),
            &bytes,
            sheet.as_deref(),
            header_row,
        )?;
        Ok(Json(response))
    } else if content_type.starts_with("application/json") {
        let bytes = to_bytes(req.into_body(), IMPORT_BODY_LIMIT)
            .await
            .map_err(|e| AppError::bad_request("INVALID_REQUEST", format!("读取请求体失败：{e}")))?;
        let payload: PreviewJsonRequest = serde_json::from_slice(&bytes).map_err(|e| {
            AppError::bad_request("INVALID_REQUEST", format!("请求体不是合法的预览请求：{e}"))
        })?;
        let response = import::preview_json(&state.cfg, payload)?;
        Ok(Json(response))
    } else {
        Err(AppError::unsupported_media_type(
            "UNSUPPORTED_MEDIA_TYPE",
            "仅支持 multipart/form-data（上传文件）或 application/json（切换预览）",
        ))
    }
}

async fn library_rows(
    State(state): State<AppState>,
    payload: Result<Json<PreviewJsonRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Vec<crate::api_types::PreviewRow>>, AppError> {
    let req = crate::repo::query::parse_json(payload)?;
    Ok(Json(import::commit::library_rows(&state, &req)?))
}

async fn library(
    State(state): State<AppState>,
    payload: Result<Json<import::commit::LibraryRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<import::commit::LibraryResult>, AppError> {
    let req = crate::repo::query::parse_json(payload)?;
    Ok(Json(import::commit::import_library(&state, req).await?))
}

async fn commit(
    State(state): State<AppState>,
    req: Request,
) -> Result<Json<ImportCommitResponse>, AppError> {
    let bytes = to_bytes(req.into_body(), IMPORT_BODY_LIMIT)
        .await
        .map_err(|e| AppError::bad_request("INVALID_REQUEST", format!("读取请求体失败：{e}")))?;
    let payload: ImportCommitRequest = serde_json::from_slice(&bytes).map_err(|e| {
        AppError::bad_request("INVALID_REQUEST", format!("请求体不是合法的提交请求：{e}"))
    })?;
    let response = import::commit_import(&state, payload).await?;
    Ok(Json(response))
}

/// GET /api/import/preview-asset/{token}/{key}：返回导入暂存阶段的图片字节（导入向导预览用）。
async fn preview_asset(
    State(state): State<AppState>,
    Path((token, key)): Path<(String, String)>,
) -> Result<Response, AppError> {
    if !crate::import::staging::is_valid_token(&token) {
        return Err(AppError::bad_request(
            "INVALID_TOKEN",
            "无效的暂存 token，请重新上传文件",
        ));
    }
    if !crate::import::staging::is_valid_asset_key(&key) {
        return Err(AppError::bad_request("INVALID_ASSET_KEY", "无效的图片资产标识"));
    }
    let Some(data) = crate::import::staging::load_asset_blob(&state.cfg, &token, &key) else {
        return Err(AppError::not_found_code(
            "ASSET_NOT_FOUND",
            "暂存图片不存在或已过期，请重新上传文件",
        ));
    };
    let lower = key.to_lowercase();
    let mime = if lower.ends_with(".svg") { "image/svg+xml" } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else {
        "application/octet-stream"
    };
    let mut resp = (StatusCode::OK, data).into_response();
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(mime),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=600"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}
