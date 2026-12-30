//! HTTP 查询串解析、路径参数与 JSON 请求体的统一处理辅助。
//!
//! 这些函数不属于领域逻辑，但被多个路由与 repo 模块复用，放在 repo 层便于共享。

use crate::error::AppError;
use axum::extract::rejection::JsonRejection;
use axum::extract::Json;
use axum::http::StatusCode;

/// 解析原始查询串（`a=1&a=2`），保留重复键，并做 form-urlencoded 解码。
pub fn parse_query(raw: Option<&str>) -> Vec<(String, String)> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    raw.split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => (decode_component(k), decode_component(v)),
            None => (decode_component(pair), String::new()),
        })
        .collect()
}

/// 解码单个查询串片段（`+` → 空格，再按 UTF-8 做百分号解码）。
fn decode_component(raw: &str) -> String {
    let replaced = raw.replace('+', " ");
    percent_encoding::percent_decode_str(&replaced)
        .decode_utf8_lossy()
        .into_owned()
}

/// 把单个查询参数值按逗号拆成多值（trim、去空）。
pub fn split_multi(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// 解析布尔查询参数：true/1/yes/on（不区分大小写）为真，其余为假。
pub fn parse_flag(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "on"
    )
}

/// 解析路径中的整数 ID；失败返回 400 `INVALID_ID`。
pub fn parse_path_id(raw: &str, what: &str) -> Result<i64, AppError> {
    raw.parse::<i64>()
        .map_err(|_| AppError::bad_request("INVALID_ID", format!("无效的{} ID：{}", what, raw)))
}

/// 解析 JSON 请求体；拒绝（语法错误 / 缺少 Content-Type）时转换为统一的 AppError。
pub fn parse_json<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, AppError> {
    payload.map(|Json(v)| v).map_err(|rej| {
        if rej.status() == StatusCode::UNSUPPORTED_MEDIA_TYPE {
            AppError::unsupported_media_type(
                "UNSUPPORTED_MEDIA_TYPE",
                "请求 Content-Type 必须为 application/json",
            )
        } else {
            AppError::bad_request(
                "INVALID_JSON",
                format!("请求体不是合法的 JSON：{}", rej.body_text()),
            )
        }
    })
}
