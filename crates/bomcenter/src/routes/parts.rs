//! 物料路由：GET/POST /parts，GET/PATCH/DELETE /parts/{id}。

use crate::api_types::{Part, PartInput, PartListResponse, PartSaveResponse};
use crate::error::AppError;
use crate::repo;
use crate::repo::parts::{PartListQuery, PartSort};
use crate::repo::query::{parse_flag, parse_json, parse_path_id, parse_query, split_multi};
use crate::state::AppState;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/parts", get(list_parts).post(create_part))
        .route(
            "/parts/{id}",
            get(get_part).patch(update_part).delete(delete_part),
        )
}

/// 把查询串解析为 PartListQuery（校验整数、排序白名单与分页范围）。
fn parse_list_query(pairs: &[(String, String)]) -> Result<PartListQuery, AppError> {
    let mut out = PartListQuery::default();
    for (key, value) in pairs {
        match key.as_str() {
            "q" => {
                let t = value.trim();
                if !t.is_empty() {
                    out.q = Some(t.to_string());
                }
            }
            "category_id" => {
                for part in split_multi(value) {
                    let id: i64 = part.parse().map_err(|_| {
                        AppError::bad_request("INVALID_QUERY", format!("category_id 必须是整数：{part}"))
                    })?;
                    out.category_ids.push(id);
                }
            }
            "manufacturer" => out.manufacturers.extend(split_multi(value)),
            "package" => out.packages.extend(split_multi(value)),
            "project_id" => {
                let t = value.trim();
                if !t.is_empty() {
                    let id: i64 = t.parse().map_err(|_| {
                        AppError::bad_request("INVALID_QUERY", format!("project_id 必须是整数：{t}"))
                    })?;
                    out.project_id = Some(id);
                }
            }
            "unused" => out.unused_only = parse_flag(value),
            "used" => out.used_only = parse_flag(value),
            "attr" => {
                let t = value.trim();
                if !t.is_empty() {
                    out.attr_filters.push(t.to_string());
                }
            }
            "sort" => {
                let t = value.trim();
                if !t.is_empty() {
                    out.sort = match t {
                        "updated_at" => PartSort::UpdatedAt,
                        "value" => PartSort::Value,
                        "category" => PartSort::Category,
                        "manufacturer" => PartSort::Manufacturer,
                        "supplier_part" => PartSort::SupplierPart,
                        "usage_count" => PartSort::UsageCount,
                        other => {
                            return Err(AppError::bad_request(
                                "INVALID_QUERY",
                                format!("不支持的排序字段：{other}"),
                            ))
                        }
                    };
                }
            }
            "order" => {
                let t = value.trim().to_ascii_lowercase();
                if !t.is_empty() {
                    out.desc = match t.as_str() {
                        "asc" => false,
                        "desc" => true,
                        other => {
                            return Err(AppError::bad_request(
                                "INVALID_QUERY",
                                format!("order 只能是 asc 或 desc：{other}"),
                            ))
                        }
                    };
                }
            }
            "page" => {
                let t = value.trim();
                if !t.is_empty() {
                    let n: i64 = t.parse().map_err(|_| {
                        AppError::bad_request("INVALID_QUERY", format!("page 必须是整数：{t}"))
                    })?;
                    out.page = if n < 1 { 1 } else { n };
                }
            }
            "page_size" => {
                let t = value.trim();
                if !t.is_empty() {
                    let n: i64 = t.parse().map_err(|_| {
                        AppError::bad_request("INVALID_QUERY", format!("page_size 必须是整数：{t}"))
                    })?;
                    out.page_size = if n < 1 {
                        1
                    } else if n > 200 {
                        200
                    } else {
                        n
                    };
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

async fn list_parts(
    State(state): State<AppState>,
    RawQuery(raw): RawQuery,
) -> Result<Json<PartListResponse>, AppError> {
    let pairs = parse_query(raw.as_deref());
    let query = parse_list_query(&pairs)?;
    let resp = repo::parts::list_parts(&state.db, &query).await?;
    Ok(Json(resp))
}

async fn create_part(
    State(state): State<AppState>,
    payload: Result<Json<PartInput>, JsonRejection>,
) -> Result<(StatusCode, Json<PartSaveResponse>), AppError> {
    let input = parse_json(payload)?;
    let resp = repo::parts::create_part(&state.db, &input).await?;
    Ok((StatusCode::CREATED, Json(resp)))
}

async fn get_part(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Part>, AppError> {
    let id = parse_path_id(&id, "物料")?;
    let mut conn = state.db.acquire().await?;
    let part = repo::parts::load_part(&mut conn, id).await?.ok_or_else(|| {
        AppError::not_found_code("PART_NOT_FOUND", format!("物料不存在：{id}"))
    })?;
    Ok(Json(part))
}

async fn update_part(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<PartInput>, JsonRejection>,
) -> Result<Json<PartSaveResponse>, AppError> {
    let id = parse_path_id(&id, "物料")?;
    let input = parse_json(payload)?;
    let resp = repo::parts::update_part(&state.db, id, &input).await?;
    Ok(Json(resp))
}

async fn delete_part(
    State(state): State<AppState>,
    Path(id): Path<String>,
    RawQuery(raw): RawQuery,
) -> Result<StatusCode, AppError> {
    let id = parse_path_id(&id, "物料")?;
    let force = parse_query(raw.as_deref())
        .iter()
        .any(|(k, v)| k == "force" && parse_flag(v));
    repo::parts::delete_part(&state.db, id, force).await?;
    Ok(StatusCode::NO_CONTENT)
}
