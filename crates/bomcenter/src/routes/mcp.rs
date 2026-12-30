//! MCP HTTP 端点：`POST /mcp`（同时挂在 `/api/mcp`）。
//!
//! - 鉴权：`Authorization: Bearer <token>` 或 `X-API-Key: <token>`；
//! - MCP 关闭 → 403 `MCP_DISABLED`；令牌未生成或不匹配 → 401 `MCP_UNAUTHORIZED`；
//! - 无状态：每个 POST 独立处理，响应 `application/json`；
//! - 通知（无 id / notifications/*）→ 202 Accepted，无 body；
//! - `GET /mcp` → 405（不提供 SSE 流）；`OPTIONS /mcp` → 204 + CORS 头。

use crate::error::AppError;
use crate::mcp;
use crate::repo;
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

/// 根路径路由器：`/mcp`。
pub fn router() -> Router<AppState> {
    Router::new().route(
        "/mcp",
        post(handle_post).get(handle_get).options(handle_options),
    )
}

/// 从请求头中提取令牌：`Authorization: Bearer <token>` 或 `X-API-Key: <token>`。
fn extract_token(headers: &HeaderMap) -> Option<String> {
    if let Some(raw) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let t = raw.trim();
        if t.len() >= 7 && t[..7].eq_ignore_ascii_case("bearer ") {
            let token = t[7..].trim();
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    if let Some(raw) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        let token = raw.trim();
        if !token.is_empty() {
            return Some(token.to_string());
        }
    }
    None
}

/// 校验 MCP 开关与令牌。
async fn authorize(state: &AppState, headers: &HeaderMap) -> Result<(), AppError> {
    let (enabled, expected) = repo::settings::mcp_config(&state.db).await?;
    if !enabled {
        return Err(AppError::forbidden(
            "MCP_DISABLED",
            "MCP 服务当前已关闭，请在「设置 → MCP 接入」中启用",
        ));
    }
    if expected.is_empty() {
        return Err(AppError::unauthorized(
            "MCP_UNAUTHORIZED",
            "尚未生成 MCP 访问令牌，请在「设置 → MCP 接入」中生成",
        ));
    }
    let Some(provided) = extract_token(headers) else {
        return Err(AppError::unauthorized(
            "MCP_UNAUTHORIZED",
            "缺少访问令牌：请使用 Authorization: Bearer <token> 或 X-API-Key: <token>",
        ));
    };
    if provided.as_bytes() != expected.as_bytes() {
        return Err(AppError::unauthorized(
            "MCP_UNAUTHORIZED",
            "MCP 访问令牌无效（可能已重新生成），请到设置页复制最新令牌",
        ));
    }
    Ok(())
}

/// POST /mcp：JSON-RPC 2.0（支持单条消息与批量数组）。
async fn handle_post(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(err) = authorize(&state, &headers).await {
        return err.into_response();
    }
    let parsed: Result<Value, _> = serde_json::from_slice(&body);
    let msg = match parsed {
        Ok(v) => v,
        Err(_) => {
            return (StatusCode::OK, Json(mcp::parse_error_body())).into_response();
        }
    };

    if let Some(arr) = msg.as_array() {
        if arr.is_empty() {
            return (
                StatusCode::OK,
                Json(mcp::invalid_request_body(
                    "Invalid Request：批量请求不能为空数组",
                )),
            )
                .into_response();
        }
        let mut out: Vec<Value> = Vec::new();
        for item in arr {
            if let Some(resp) = mcp::dispatch(&state, item).await {
                out.push(resp);
            }
        }
        if out.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return (StatusCode::OK, Json(Value::Array(out))).into_response();
    }

    match mcp::dispatch(&state, &msg).await {
        Some(resp) => (StatusCode::OK, Json(resp)).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// GET /mcp：不提供 SSE 流，返回 405。
async fn handle_get() -> Response {
    let body = json!({
        "error": {
            "code": "METHOD_NOT_ALLOWED",
            "message": "MCP 端点只接受 POST（无状态 Streamable HTTP，不提供 SSE 流）"
        }
    });
    let mut resp = (StatusCode::METHOD_NOT_ALLOWED, Json(body)).into_response();
    resp.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("POST, OPTIONS"));
    resp
}

/// OPTIONS /mcp：CORS 预检。
async fn handle_options() -> Response {
    let mut resp = StatusCode::NO_CONTENT.into_response();
    let h = resp.headers_mut();
    h.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("POST, GET, OPTIONS"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(
            "Content-Type, Authorization, X-API-Key, Accept, Mcp-Session-Id, MCP-Protocol-Version",
        ),
    );
    h.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("86400"),
    );
    resp
}

/// 供 `GET /mcp` 的 405 判断复用（保留 `get` 导入用途）。
#[allow(dead_code)]
fn _method_get() -> axum::routing::MethodRouter<AppState> {
    get(handle_get)
}
