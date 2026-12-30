//! 导入模块入口：上传解析、预览响应生成、暂存与提交。
//!
//! - [`parse_upload`]：按扩展名 + 魔数识别格式（CSV / 工作簿 / 嘉立创工程）并解析为
//!   [`StagedData`]（表格保存全部原始行；嘉立创工程保存全部分组后的 BOM 行）；
//! - [`preview_from_upload_bytes`] / [`preview_json`]：生成 `PreviewResponse` 并落盘暂存；
//! - [`commit_import`]：读取暂存、重新生成待导入行并在单个事务内落库。

pub mod commit;
pub mod jlc;
pub mod staging;
pub mod table;

pub use commit::commit_import;

use crate::api_types::{
    ColumnMapping, ImportWarning, PreviewAsset, PreviewJsonRequest, PreviewResponse,
};
use crate::config::Config;
use crate::error::AppError;
use crate::import::staging::{StagedData, TableData};
use axum::http::StatusCode;

const ZIP_MAGIC_LOCAL: &[u8; 4] = b"PK\x03\x04";
const ZIP_MAGIC_EMPTY: &[u8; 4] = b"PK\x05\x06";
const OLE_MAGIC: &[u8; 4] = &[0xD0, 0xCF, 0x11, 0xE0];
const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";

/// 构造一条导入提示。
pub fn warning(
    row: Option<usize>,
    level: &str,
    code: &str,
    message: impl Into<String>,
) -> ImportWarning {
    ImportWarning {
        row,
        level: level.to_string(),
        code: code.to_string(),
        message: message.into(),
    }
}

pub fn upload_too_large(cfg: &Config) -> AppError {
    AppError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "FILE_TOO_LARGE",
        format!(
            "上传文件超过大小上限（{} MB）",
            cfg.max_upload_bytes / (1024 * 1024)
        ),
    )
}

fn unsupported_eprj2() -> AppError {
    AppError::new(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "UNSUPPORTED_EPRJ2",
        "旧版 .eprj/.eprj2 离线工程无法直接解析，请在嘉立创EDA专业版中另存/导出为 .epro2 工程文件后再导入",
    )
}

/// 只保留 basename（兼容 `/` 与 `\` 路径分隔），去掉控制字符并限制长度。
pub fn sanitize_original_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = base.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return "upload".to_string();
    }
    jlc::truncate_chars(trimmed, staging::MAX_ORIGINAL_NAME_LEN)
}

/// 取文件名主干（去掉最后一个 `.ext`）。
pub fn file_stem(name: &str) -> String {
    let trimmed = name.trim();
    match trimmed.rfind('.') {
        Some(index) if index > 0 => trimmed[..index].trim().to_string(),
        _ => trimmed.to_string(),
    }
}

fn extension_lower(name: &str) -> String {
    match name.rfind('.') {
        Some(index) if index + 1 < name.len() => name[index + 1..].trim().to_lowercase(),
        _ => String::new(),
    }
}

/// 由文件名生成建议工程名：去扩展名、trim、最长 100 字符；为空时用“未命名工程”。
pub fn suggested_project_name_from_filename(name: &str) -> String {
    let stem = jlc::clean_project_name(&file_stem(name));
    if stem.is_empty() {
        "未命名工程".to_string()
    } else {
        jlc::truncate_chars(&stem, staging::MAX_PROJECT_NAME_LEN)
    }
}

fn jlc_from_zip(
    bytes: &[u8],
    ext_format: &str,
    original_name: &str,
    suggested: &str,
) -> Result<StagedData, AppError> {
    match jlc::parse_zip(bytes, ext_format, suggested)? {
        jlc::ZipOutcome::Jlc {
            parsed,
            detected_format,
            suggested_project_name,
        } => {
            let assets = staging::staged_assets_from(&parsed.assets);
            let mut staged = StagedData::jlc(
                &detected_format,
                original_name.to_string(),
                suggested_project_name,
                parsed.items,
                parsed.warnings,
                parsed.stats,
            );
            staged.assets = assets;
            Ok(staged)
        }
        jlc::ZipOutcome::Table(table) => Ok(StagedData::table(
            "xlsx",
            original_name.to_string(),
            suggested.to_string(),
            table,
        )),
    }
}

fn parse_container_or_stream(
    bytes: &[u8],
    ext_format: &str,
    original_name: &str,
    suggested: &str,
) -> Result<StagedData, AppError> {
    if bytes.starts_with(ZIP_MAGIC_LOCAL) || bytes.starts_with(ZIP_MAGIC_EMPTY) {
        return jlc_from_zip(bytes, ext_format, original_name, suggested);
    }
    // 兼容把单页记录流直接命名为 .epro 的情况。
    let text = table::decode_text(bytes);
    let first = text.lines().map(|l| l.trim()).find(|l| !l.is_empty());
    if let Some(line) = first {
        if line.starts_with('{') && line.contains("||") {
            let parsed = jlc::parse_jlc_single_text(&text)?;
            return Ok(StagedData::jlc(
                ext_format,
                original_name.to_string(),
                suggested.to_string(),
                parsed.items,
                parsed.warnings,
                parsed.stats,
            ));
        }
    }
    Err(AppError::bad_request(
        "INVALID_FILE",
        format!("{ext_format} 文件不是有效的 ZIP 工程包或记录流"),
    ))
}

fn parse_unknown_format(
    bytes: &[u8],
    original_name: &str,
    suggested: &str,
) -> Result<StagedData, AppError> {
    if bytes.starts_with(ZIP_MAGIC_LOCAL) || bytes.starts_with(ZIP_MAGIC_EMPTY) {
        return jlc_from_zip(bytes, "", original_name, suggested);
    }
    if bytes.starts_with(OLE_MAGIC) {
        let table = table::parse_workbook_bytes(bytes)?;
        return Ok(StagedData::table(
            "xls",
            original_name.to_string(),
            suggested.to_string(),
            table,
        ));
    }
    if bytes.contains(&0) {
        return Err(AppError::bad_request("INVALID_FILE", "无法识别的文件格式"));
    }
    let text = table::decode_text(bytes);
    if let Some(first) = text.lines().map(|l| l.trim()).find(|l| !l.is_empty()) {
        if first.starts_with('{') && first.contains("||") {
            let parsed = jlc::parse_jlc_single_text(&text)?;
            return Ok(StagedData::jlc(
                "jlc_esch",
                original_name.to_string(),
                suggested.to_string(),
                parsed.items,
                parsed.warnings,
                parsed.stats,
            ));
        }
    }
    let table = table::parse_csv(bytes)?;
    Ok(StagedData::table(
        "csv",
        original_name.to_string(),
        suggested.to_string(),
        table,
    ))
}

/// 解析上传字节为暂存结构（不写盘、不生成 token）。
///
/// 格式识别顺序：SQLite 魔数 → 旧版 `.eprj/.eprj2` → 扩展名 → 魔数兜底。
pub fn parse_upload(cfg: &Config, filename: &str, bytes: &[u8]) -> Result<StagedData, AppError> {
    if bytes.len() > cfg.max_upload_bytes {
        return Err(upload_too_large(cfg));
    }
    let original_name = sanitize_original_name(filename);
    let ext = extension_lower(&original_name);
    if bytes.starts_with(SQLITE_MAGIC) {
        return Err(unsupported_eprj2());
    }
    if matches!(ext.as_str(), "eprj" | "eprj2") {
        return Err(unsupported_eprj2());
    }
    let suggested = suggested_project_name_from_filename(&original_name);

    match ext.as_str() {
        "csv" | "tsv" | "txt" => {
            let table = table::parse_csv(bytes)?;
            Ok(StagedData::table(
                "csv",
                original_name,
                suggested,
                table,
            ))
        }
        "xlsx" | "xlsm" => {
            let table = table::parse_workbook_bytes(bytes)?;
            Ok(StagedData::table(
                "xlsx",
                original_name,
                suggested,
                table,
            ))
        }
        "xls" => {
            let table = table::parse_workbook_bytes(bytes)?;
            Ok(StagedData::table("xls", original_name, suggested, table))
        }
        "xlsb" => {
            let table = table::parse_workbook_bytes(bytes)?;
            Ok(StagedData::table(
                "xlsb",
                original_name,
                suggested,
                table,
            ))
        }
        "ods" => {
            let table = table::parse_workbook_bytes(bytes)?;
            Ok(StagedData::table("ods", original_name, suggested, table))
        }
        "epro2" => parse_container_or_stream(bytes, "jlc_epro2", &original_name, &suggested),
        "epro" => parse_container_or_stream(bytes, "jlc_epro", &original_name, &suggested),
        "eprj3" => parse_container_or_stream(bytes, "jlc_eprj3", &original_name, &suggested),
        "esch" | "esch2" => {
            let text = table::decode_text(bytes);
            let parsed = jlc::parse_jlc_single_text(&text)?;
            Ok(StagedData::jlc(
                "jlc_esch",
                original_name,
                suggested,
                parsed.items,
                parsed.warnings,
                parsed.stats,
            ))
        }
        _ => parse_unknown_format(bytes, &original_name, &suggested),
    }
}

/// 根据暂存数据与可选覆盖项生成预览响应。
pub fn build_preview_response(
    token: &str,
    staged: &StagedData,
    sheet: Option<&str>,
    header_row: Option<usize>,
    mapping: Option<&ColumnMapping>,
    attribute_columns: Option<&[usize]>,
) -> Result<PreviewResponse, AppError> {
    match staged.kind.as_str() {
        staging::KIND_TABLE => {
            let table = staged.table.as_ref().ok_or_else(|| {
                AppError::internal("staged table missing", "暂存数据缺少表格内容")
            })?;
            build_table_response(
                token,
                staged,
                table,
                sheet,
                header_row,
                mapping,
                attribute_columns,
            )
        }
        staging::KIND_JLC => Ok(build_jlc_response(token, staged)),
        other => Err(AppError::internal(
            "staged kind unknown",
            format!("未知的暂存数据类型：{other}"),
        )),
    }
}

fn build_table_response(
    token: &str,
    staged: &StagedData,
    table: &TableData,
    sheet: Option<&str>,
    header_row: Option<usize>,
    mapping: Option<&ColumnMapping>,
    attribute_columns: Option<&[usize]>,
) -> Result<PreviewResponse, AppError> {
    let analyzed = table::analyze_table(table, sheet, header_row, mapping, attribute_columns)?;
    Ok(PreviewResponse {
        token: token.to_string(),
        kind: staging::KIND_TABLE.to_string(),
        detected_format: staged.detected_format.clone(),
        original_name: staged.original_name.clone(),
        sheets: analyzed.sheets,
        sheet: Some(analyzed.sheet),
        header_row: Some(analyzed.header_row),
        headers: analyzed.headers,
        mapping: Some(analyzed.mapping),
        attribute_columns: analyzed.attribute_columns,
        preview_rows: analyzed
            .rows
            .into_iter()
            .take(table::PREVIEW_ROW_LIMIT)
            .collect(),
        items: None,
        warnings: analyzed.warnings,
        stats: analyzed.stats,
        suggested_project_name: staged.suggested_project_name.clone(),
        assets: preview_assets_from(staged),
    })
}

/// 暂存资产元数据 → 预览响应（图片字节走 `/api/import/preview-asset/{token}/{key}`）。
fn preview_assets_from(staged: &StagedData) -> Vec<PreviewAsset> {
    staged
        .assets
        .iter()
        .map(|a| PreviewAsset {
            key: a.key.clone(),
            kind: a.kind.clone(),
            name: a.name.clone(),
            doc_uuid: a.doc_uuid.clone(),
            mime: a.mime.clone(),
            width: a.width,
            height: a.height,
            byte_size: a.byte_size,
        })
        .collect()
}

fn build_jlc_response(token: &str, staged: &StagedData) -> PreviewResponse {
    let items = staged.jlc_items.as_deref().unwrap_or(&[]);
    PreviewResponse {
        token: token.to_string(),
        kind: staging::KIND_JLC.to_string(),
        detected_format: staged.detected_format.clone(),
        original_name: staged.original_name.clone(),
        sheets: Vec::new(),
        sheet: None,
        header_row: None,
        headers: Vec::new(),
        mapping: None,
        attribute_columns: Vec::new(),
        preview_rows: Vec::new(),
        items: Some(
            items
                .iter()
                .take(jlc::JLC_PREVIEW_LIMIT)
                .cloned()
                .collect(),
        ),
        warnings: staged.jlc_warnings.clone(),
        stats: staged.jlc_stats.clone().unwrap_or_default(),
        suggested_project_name: staged.suggested_project_name.clone(),
        assets: preview_assets_from(staged),
    }
}

/// 上传字节解析 + 生成 token + 写暂存 + 返回预览响应（同步实现，路由与测试共用）。
///
/// 先按请求的 sheet/header_row 生成预览（校验失败不写暂存），再清理过期暂存并落盘。
pub fn preview_from_upload_bytes(
    cfg: &Config,
    filename: &str,
    bytes: &[u8],
    sheet: Option<&str>,
    header_row: Option<usize>,
) -> Result<PreviewResponse, AppError> {
    let staged = parse_upload(cfg, filename, bytes)?;
    let token = staging::new_token();
    let response = build_preview_response(&token, &staged, sheet, header_row, None, None)?;
    staging::cleanup_staging(cfg);
    staging::save_staged(cfg, &token, &staged)?;
    // 图片资产字节另存到 `<token>.assets/`（失败不影响预览，只是预览图不可见）。
    if !staged.assets.is_empty() {
        // 重新解析一次以拿到图片字节：表格类没有资产，只有嘉立创 ZIP 会走到这里。
        if let Ok(jlc::ZipOutcome::Jlc { parsed, .. }) =
            jlc::parse_zip(bytes, &staged.detected_format, &staged.suggested_project_name)
        {
            for asset in &parsed.assets {
                let _ = staging::save_asset_blob(cfg, &token, &asset.key, &asset.data);
            }
        }
    }
    Ok(response)
}

/// JSON 预览：读取暂存后按新的 sheet/header_row/映射/属性列重新生成响应。
pub fn preview_json(cfg: &Config, req: PreviewJsonRequest) -> Result<PreviewResponse, AppError> {
    staging::cleanup_staging(cfg);
    let staged = staging::load_staged(cfg, &req.token)?;
    build_preview_response(
        &req.token,
        &staged,
        req.sheet.as_deref(),
        req.header_row,
        req.mapping.as_ref(),
        req.attribute_columns.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_basename_and_extracts_stem() {
        assert_eq!(sanitize_original_name(r"C:\tmp\BOM 1.csv"), "BOM 1.csv");
        assert_eq!(sanitize_original_name("/a/b/board.xlsx"), "board.xlsx");
        assert_eq!(sanitize_original_name("   "), "upload");
        assert_eq!(file_stem("BOM-final-20261114.csv"), "BOM-final-20261114");
        assert_eq!(
            suggested_project_name_from_filename("BOM-final-20261114.csv"),
            "BOM-final-20261114"
        );
        assert_eq!(
            suggested_project_name_from_filename("wintsa-fuckBms-GPS-V1.0-20261114.epro2"),
            "wintsa-fuckBms-GPS-V1.0-20261114"
        );
    }
}
