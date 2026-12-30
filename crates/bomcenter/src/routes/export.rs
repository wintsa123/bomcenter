//! CSV 导出路由：GET /projects/{id}/export.csv。
//!
//! 输出 UTF-8 BOM 开头、CRLF 行尾的 CSV，行序与 GET /api/projects/{id} 一致。

use crate::error::AppError;
use crate::repo;
use crate::state::AppState;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

pub fn router() -> Router<AppState> {
    Router::new().route("/projects/{id}/export.csv", get(export_csv))
}

/// 导出表头（与前端 / docs 约定一致）。
const EXPORT_HEADER: [&str; 15] = [
    "序号",
    "分类",
    "位号",
    "数量",
    "数值或型号",
    "封装",
    "厂家型号",
    "厂家",
    "供应商",
    "立创料号",
    "装配",
    "确认状态",
    "备注",
    "描述",
    "特殊属性",
];

/// RFC 5987 attr-char 的保守集合：字母数字以及 `- . _ ~` 不编码，其余按 UTF-8 字节百分号编码。
const FILENAME_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

async fn export_csv(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let project_id = repo::query::parse_path_id(&id, "工程")?;
    let mut conn = state.db.acquire().await?;
    let detail = repo::projects::load_project_detail(&mut conn, project_id).await?;

    // 生成 CSV：csv crate 负责引号转义；CRLF 行尾
    let mut writer = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(Vec::<u8>::new());
    writer
        .write_record(EXPORT_HEADER)
        .map_err(|e| AppError::internal("write csv header", e))?;
    for (idx, item) in detail.items.iter().enumerate() {
        // 特殊属性：`标签=值`，按属性 sort_order（attributes 已按 sort_order, attribute_id 排序），"; " 连接
        let attrs = item
            .part
            .attributes
            .iter()
            .map(|a| format!("{}={}", a.label, a.value_text))
            .collect::<Vec<String>>()
            .join("; ");
        let row = [
            (idx + 1).to_string(),
            item.part.category_name.clone(),
            item.designators.clone(),
            item.qty.to_string(),
            item.part.value.clone(),
            item.part.package.clone(),
            item.part.mpn.clone(),
            item.part.manufacturer.clone(),
            item.part.supplier.clone(),
            item.part.supplier_part.clone(),
            item.assembly.clone(),
            item.confirm_status.clone(),
            item.note.clone(),
            item.part.description.clone(),
            attrs,
        ];
        writer
            .write_record(&row)
            .map_err(|e| AppError::internal("write csv row", e))?;
    }
    let csv_bytes = writer
        .into_inner()
        .map_err(|e| AppError::internal("flush csv", e))?;

    // UTF-8 BOM + 正文
    let mut body = Vec::with_capacity(csv_bytes.len() + 3);
    body.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    body.extend_from_slice(&csv_bytes);

    // 响应头
    let encoded_name = utf8_percent_encode(&detail.project.name, FILENAME_ENCODE_SET).to_string();
    let disposition = format!(
        "attachment; filename=\"project-{project_id}.csv\"; filename*=UTF-8''{encoded_name}.csv"
    );
    let disposition_value = HeaderValue::from_str(&disposition)
        .map_err(|e| AppError::internal("build content-disposition", e))?;

    let mut resp = Response::new(Body::from(body));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(header::CONTENT_DISPOSITION, disposition_value);
    Ok(resp)
}
