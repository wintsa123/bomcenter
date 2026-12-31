//! 物料路由：GET/POST /parts，GET/PATCH/DELETE /parts/{id}，
//! PUT /parts/{id}/stock，GET /parts/{id}/stock-movements。

use crate::api_types::{
    Part, PartInput, PartListResponse, PartSaveResponse, StockMovementsResponse, StockUpdateRequest,
};
use crate::error::AppError;
use crate::repo;
use crate::repo::parts::{PartListQuery, PartSort, StockFilter};
use crate::repo::query::{parse_flag, parse_json, parse_path_id, parse_query, split_multi};
use crate::state::AppState;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Multipart, Path, RawQuery, State};
use axum::http::header;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/parts/remove", axum::routing::post(remove_from_library))
        .route("/parts", get(list_parts).post(create_part))
        .route(
            "/parts/{id}",
            get(get_part).patch(update_part).delete(delete_part),
        )
        .route("/parts/{id}/stock", put(update_stock))
        .route("/parts/{id}/stock-movements", get(stock_movements))
        .route(
            "/parts/{id}/image",
            get(get_part_image).put(upload_part_image).delete(delete_part_image),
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
            "stock" => {
                let t = value.trim().to_ascii_lowercase();
                match t.as_str() {
                    // 显式 stock=all：不按库存状态过滤，并包含可用量 <= 0 的物料
                    "all" => {
                        out.stock = None;
                        out.include_unavailable = true;
                    }
                    "" => out.stock = None,
                    "in" => out.stock = Some(StockFilter::In),
                    "low" => out.stock = Some(StockFilter::Low),
                    "out" => out.stock = Some(StockFilter::Out),
                    "over" => out.stock = Some(StockFilter::Over),
                    other => {
                        return Err(AppError::bad_request(
                            "INVALID_QUERY",
                            format!(
                                "stock 只能是 in / low / out / over / all，收到：{other}"
                            ),
                        ))
                    }
                }
            }
            // in_stock=true 等价 stock=in（有可用库存）
            "in_stock" => {
                if parse_flag(value) {
                    out.stock = Some(StockFilter::In);
                }
            }
            "include_unavailable" => out.include_unavailable = parse_flag(value),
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
                        "relevance" => PartSort::Relevance,
                        "updated_at" => PartSort::UpdatedAt,
                        "value" => PartSort::Value,
                        "category" => PartSort::Category,
                        "manufacturer" => PartSort::Manufacturer,
                        "supplier_part" => PartSort::SupplierPart,
                        "usage_count" => PartSort::UsageCount,
                        "available" => PartSort::Available,
                        "stock" => PartSort::Stock,
                        "reserved" => PartSort::Reserved,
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
    if out.q.is_some() && !pairs.iter().any(|(k, v)| k == "sort" && !v.is_empty()) {
        out.sort = PartSort::Relevance;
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

async fn remove_from_library(
    State(state): State<AppState>,
    payload: Result<Json<Vec<repo::stock::Removal>>, JsonRejection>,
) -> Result<StatusCode, AppError> {
    repo::stock::remove_from_library(&state.db, parse_json(payload)?).await?;
    Ok(StatusCode::NO_CONTENT)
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

/// PUT /api/parts/{id}/stock：`{qty}` 设为绝对值或 `{delta}` 增减量（二选一）。
async fn update_stock(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<StockUpdateRequest>, JsonRejection>,
) -> Result<Json<Part>, AppError> {
    let id = parse_path_id(&id, "物料")?;
    let req = parse_json(payload)?;
    let part = repo::stock::update_stock(&state.db, id, &req).await?;
    Ok(Json(part))
}

/// GET /api/parts/{id}/stock-movements?limit=50：库存流水（新的在前）。
async fn stock_movements(
    State(state): State<AppState>,
    Path(id): Path<String>,
    RawQuery(raw): RawQuery,
) -> Result<Json<StockMovementsResponse>, AppError> {
    let id = parse_path_id(&id, "物料")?;
    let mut limit: i64 = 50;
    for (key, value) in parse_query(raw.as_deref()) {
        if key == "limit" {
            let t = value.trim();
            if !t.is_empty() {
                let n: i64 = t.parse().map_err(|_| {
                    AppError::bad_request("INVALID_QUERY", format!("limit 必须是整数：{t}"))
                })?;
                limit = n.clamp(1, 200);
            }
        }
    }
    let resp = repo::stock::list_movements(&state.db, id, limit).await?;
    Ok(Json(resp))
}

/// GET /api/parts/{id}/image：返回物料图片（缓存 + 按需从 LCSC/JLCPCB 抓取）。
async fn get_part_image(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let id = parse_path_id(&id, "物料")?;
    let image =
        repo::images::get_or_fetch(&state.http, state.cfg.image_fetch, &state.db, id).await?;
    match image {
        Some(img) => {
            let mut resp = (StatusCode::OK, img.data).into_response();
            let headers = resp.headers_mut();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_str(&img.mime)
                    .unwrap_or(HeaderValue::from_static("application/octet-stream")),
            );
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=3600"),
            );
            headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            Ok(resp)
        }
        None => Err(AppError::not_found_code("IMAGE_NOT_FOUND", "该物料暂无图片")),
    }
}

/// PUT /api/parts/{id}/image：上传图片（multipart 字段 file，PNG/JPEG/WebP，<=2MB）。
async fn upload_part_image(
    State(state): State<AppState>,
    Path(id): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<Part>, AppError> {
    let id = parse_path_id(&id, "物料")?;
    let mut data: Option<Vec<u8>> = None;
    let mut content_type = String::new();
    while let Some(mut field) = multipart.next_field().await.map_err(|e| {
        AppError::bad_request("INVALID_REQUEST", format!("无法解析 multipart 请求：{e}"))
    })? {
        if field.name() == Some("file") {
            if let Some(ct) = field.content_type() {
                content_type = ct.to_string();
            }
            let mut buf: Vec<u8> = Vec::new();
            while let Some(chunk) = field.chunk().await.map_err(|e| {
                AppError::bad_request("INVALID_REQUEST", format!("读取上传图片失败：{e}"))
            })? {
                if buf.len().saturating_add(chunk.len()) > 2 * 1024 * 1024 {
                    return Err(AppError::bad_request(
                        "INVALID_IMAGE",
                        "图片大小不能超过 2MB",
                    ));
                }
                buf.extend_from_slice(&chunk);
            }
            data = Some(buf);
        } else {
            let _ = field.bytes().await;
        }
    }
    let bytes = data.ok_or_else(|| {
        AppError::bad_request("INVALID_IMAGE", "缺少图片文件字段 file")
    })?;
    let part = repo::images::save_uploaded(&state.db, id, &content_type, &bytes).await?;
    Ok(Json(part))
}

/// DELETE /api/parts/{id}/image：清除图片缓存（下次 GET 重新抓取）。
async fn delete_part_image(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, AppError> {
    let id = parse_path_id(&id, "物料")?;
    repo::images::clear(&state.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
