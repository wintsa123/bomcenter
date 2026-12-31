//! 导入模块入口：上传解析、预览响应生成、暂存与提交。
//!
//! - [`parse_upload`]：按扩展名 + 魔数识别格式（CSV / 工作簿 / 嘉立创工程）并解析为
//!   [`StagedData`]（表格保存全部原始行；嘉立创工程保存全部分组后的 BOM 行）；
//! - [`preview_from_upload_bytes`] / [`preview_json`]：生成 `PreviewResponse` 并落盘暂存；
//! - [`commit_import`]：读取暂存、重新生成待导入行并在单个事务内落库。

pub mod altium;
pub mod board3d;
pub mod commit;
pub mod eagle;
pub mod eda;
mod schematic_bom;
pub mod jlc;
pub mod jlc_pcb;
pub(crate) mod pcb_preview;
pub mod kicad;
pub mod kicad_cli;
mod schematic;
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

            let mut staged = StagedData::jlc(
                &detected_format,
                original_name.to_string(),
                suggested_project_name,
                parsed.items,
                parsed.warnings,
                parsed.stats,
            );

            staged.assets = staging::staged_assets_from(&parsed.assets);
            staged.blobs = parsed.assets;
            staged.board_model = parsed.board_model;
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

fn staged_from_eda(
    parsed: eda::EdaParsed,
    detected_format: &str,
    original_name: String,
    suggested: String,
) -> StagedData {
    let mut staged = StagedData::jlc(
        detected_format,
        original_name,
        suggested,
        parsed.items,
        parsed.warnings,
        parsed.stats,
    );
    staged.board_model = parsed.board_model;
    if let Some(board) = staged.board_model.as_mut().filter(|b|b["pins"].is_array()) {
        for (i,b) in board["other_boards"].as_array_mut().into_iter().flatten().enumerate() {
            b["doc_uuid"]=format!("board-{}",i+1).into();
        }
        board["doc_uuid"]="board-0".into();
        if board["name"].is_null(){board["name"]=staged.suggested_project_name.clone().into();}
        staged.blobs=pcb_preview::missing(board,&[],0,0);
        staged.assets=staging::staged_assets_from(&staged.blobs);
    }
    staged
}

/// 是否为 XML 格式的 Eagle 文件（`.sch` / `.brd`）。
fn looks_like_eagle_xml(text: &str) -> bool {
    let head: String = text.chars().take(4096).collect();
    head.contains("<eagle") || (head.contains("<drawing") && head.contains("<schematic"))
        || (head.contains("<drawing") && head.contains("<board"))
}

/// 判断 CFB 复合文档是否包含指定流（用于在未知扩展名/OLE 魔数时区分 Altium 与 xls）。
fn cfb_has_stream(bytes: &[u8], path: &str) -> bool {
    let Ok(cf) = cfb::CompoundFile::open(std::io::Cursor::new(bytes)) else {
        return false;
    };
    let mut cf = cf;
    cf.open_stream(path).is_ok()
}

/// 打包工程（.zip）分类解析：KiCad / Eagle / Altium / 嘉立创 / 表格。
fn parse_zip_any(
    bytes: &[u8],
    original_name: &str,
    suggested: &str,
) -> Result<StagedData, AppError> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("压缩包解析失败：{e}")))?;
    let mut has_kicad = false;
    let mut has_eagle = false;
    let mut has_altium = false;
    let mut has_jlc = false;
    let mut has_workbook = false;
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index_raw(index) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/").to_lowercase();
        if name.contains("__macosx/") || name.ends_with("/.ds_store") {
            continue;
        }
        if name.ends_with(".kicad_pcb") || name.ends_with(".kicad_sch") {
            has_kicad = true;
        } else if name.ends_with(".schdoc") || name.ends_with(".pcbdoc") {
            has_altium = true;
        } else if name.ends_with(".sch") || name.ends_with(".brd") {
            has_eagle = true;
        } else if name.ends_with(".epru") || name.ends_with(".esch") || name.ends_with(".esch2") {
            has_jlc = true;
        } else if name == "xl/workbook.xml" {
            has_workbook = true;
        }
    }
    if has_kicad {
        let parsed = kicad::parse_kicad_zip(bytes)?;
        return Ok(staged_from_eda(
            parsed,
            "kicad_zip",
            original_name.to_string(),
            suggested.to_string(),
        ));
    }
    if has_altium {
        let parsed = altium::parse_altium_zip(bytes)?;
        return Ok(staged_from_eda(
            parsed,
            "altium_zip",
            original_name.to_string(),
            suggested.to_string(),
        ));
    }
    if has_eagle {
        let parsed = eagle::parse_eagle_zip(bytes)?;
        return Ok(staged_from_eda(
            parsed,
            "eagle_zip",
            original_name.to_string(),
            suggested.to_string(),
        ));
    }
    if has_jlc || has_workbook {
        return jlc_from_zip(bytes, "", original_name, suggested);
    }
    Err(AppError::bad_request(
        "INVALID_FILE",
        "压缩包中未找到可识别的工程内容（支持 KiCad / Eagle / Altium / 嘉立创工程包，或含工作簿的 xlsx）",
    ))
}

/// 按扩展名尝试用外部 KiCad 转换器转换非原生支持的 EDA 文件。
fn convert_via_kicad_cli(
    kind: &str,
    detected_format: &str,
    original_name: &str,
    suggested: &str,
    bytes: &[u8],
) -> Result<StagedData, AppError> {
    let parsed = kicad_cli::convert(kind, original_name, bytes)?;
    Ok(staged_from_eda(
        parsed,
        detected_format,
        original_name.to_string(),
        suggested.to_string(),
    ))
}

/// 按内容嗅探 KiCad/Eagle 文本格式（扩展名未知时使用）；不是 EDA 文本返回 None。
fn sniff_text_eda(
    text: &str,
    original_name: &str,
    suggested: &str,
) -> Option<Result<StagedData, AppError>> {
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with("(kicad_pcb") {
        return Some(
            kicad::parse_kicad_pcb(text)
                .map(|p| staged_from_eda(p, "kicad_pcb", original_name.to_string(), suggested.to_string())),
        );
    }
    if trimmed.starts_with("(kicad_sch") {
        return Some(
            kicad::parse_kicad_sch(text)
                .map(|p| staged_from_eda(p, "kicad_sch", original_name.to_string(), suggested.to_string())),
        );
    }
    if looks_like_eagle_xml(trimmed) {
        let is_board = trimmed.contains("<board") && !trimmed.contains("<schematic");
        let parsed = if is_board {
            eagle::parse_eagle_brd(text).map(|p| {
                staged_from_eda(p, "eagle_brd", original_name.to_string(), suggested.to_string())
            })
        } else {
            eagle::parse_eagle_sch(text).map(|p| {
                staged_from_eda(p, "eagle_sch", original_name.to_string(), suggested.to_string())
            })
        };
        return Some(parsed);
    }
    None
}

/// 未知扩展名：ZIP / OLE / 文本嗅探 / 表格兜底。
fn parse_misc_format(
    bytes: &[u8],
    original_name: &str,
    suggested: &str,
) -> Result<StagedData, AppError> {
    if bytes.starts_with(ZIP_MAGIC_LOCAL) || bytes.starts_with(ZIP_MAGIC_EMPTY) {
        return parse_zip_any(bytes, original_name, suggested);
    }
    if bytes.starts_with(OLE_MAGIC) {
        if cfb_has_stream(bytes, "/FileHeader") {
            let parsed = altium::parse_altium_schdoc(bytes)?;
            return Ok(staged_from_eda(
                parsed,
                "altium_schdoc",
                original_name.to_string(),
                suggested.to_string(),
            ));
        }
        if cfb_has_stream(bytes, "/Components6/Data") || cfb_has_stream(bytes, "/Components/Data") {
            match altium::parse_altium_pcbdoc(bytes) {
                Ok(parsed) => {
                    return Ok(staged_from_eda(
                        parsed,
                        "altium_pcbdoc",
                        original_name.to_string(),
                        suggested.to_string(),
                    ))
                }
                Err(err) if err.code == "UNSUPPORTED_ALTIUM_PCBDOC" => {
                    // 尝试外部 KiCad CLI；未配置时返回 Altium 的友好提示
                    return convert_via_kicad_cli(
                        "pcb",
                        "altium_pcbdoc",
                        original_name,
                        suggested,
                        bytes,
                    )
                    .map_err(|ce| {
                        if ce.code == "KICAD_CLI_NOT_CONFIGURED" {
                            err
                        } else {
                            ce
                        }
                    });
                }
                Err(err) => return Err(err),
            }
        }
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
    if let Some(result) = sniff_text_eda(&text, original_name, suggested) {
        return result;
    }
    if let Some(first) = text.lines().map(|l| l.trim()).find(|l| !l.is_empty()) {
        if first.starts_with('{') && first.contains("||") {
            let parsed = jlc::parse_jlc_single_text(&text)?;
            let mut staged = StagedData::jlc(
                "jlc_esch",
                original_name.to_string(),
                suggested.to_string(),
                parsed.items,
                parsed.warnings,
                parsed.stats,
            );
            staged.assets = staging::staged_assets_from(&parsed.assets);
            staged.blobs = parsed.assets;
            staged.board_model = parsed.board_model;
            return Ok(staged);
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
            let mut staged = StagedData::jlc(
                ext_format,
                original_name.to_string(),
                suggested.to_string(),
                parsed.items,
                parsed.warnings,
                parsed.stats,
            );
            staged.assets = staging::staged_assets_from(&parsed.assets);
            staged.blobs = parsed.assets;
            staged.board_model = parsed.board_model;
            return Ok(staged);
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
    parse_misc_format(bytes, original_name, suggested)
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

    let native = |text: &str, format: &'static str| {
        schematic_bom::parse(text, format).map(|(p,format)| staged_from_eda(p, format, original_name.clone(), suggested.clone()))
    };
    match ext.as_str() {
        "fzz" => {
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
                .map_err(|_|AppError::bad_request("INVALID_FILE","Fritzing 工程包损坏"))?;
            if archive.len()>jlc::MAX_ZIP_ENTRIES {
                return Err(AppError::bad_request("INVALID_FILE","Fritzing 压缩包条目过多"));
            }
            let index = archive.file_names().position(|s|s.to_lowercase().ends_with(".fz"))
                .ok_or_else(||AppError::bad_request("INVALID_FILE","缺少 .fz 工程文件"))?;
            let mut budget=jlc::MAX_ZIP_UNCOMPRESSED_BYTES.saturating_sub(cfg.max_upload_bytes as u64);
            let xml=jlc::read_zip_entry(&mut archive,index,&mut budget)?;
            native(&table::decode_text(&xml), "xml")
        }
        "fz" | "xml" | "ipc2581" | "net" | "ascnet" | "tel" => {
            let text = table::decode_text(bytes);
            let trimmed=text.trim_start_matches('\u{feff}').trim_start();
            if trimmed.starts_with("(export") {
                return Ok(staged_from_eda(kicad::parse_netlist(trimmed)?, "kicad_net", original_name,suggested));
            }
            if trimmed.starts_with('*') {return native(trimmed,"pads_net");}
            if trimmed.starts_with('[') {return native(trimmed,"protel_net");}
            native(trimmed,"xml")
        }
        "json" => native(&table::decode_text(bytes), "easyeda"),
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
            let mut staged = StagedData::jlc(
                "jlc_esch",
                original_name,
                suggested,
                parsed.items,
                parsed.warnings,
                parsed.stats,
            );
            staged.assets = staging::staged_assets_from(&parsed.assets);
            staged.blobs = parsed.assets;
            staged.board_model = parsed.board_model;
            Ok(staged)
        }
        "zip" => parse_zip_any(bytes, &original_name, &suggested),
        "kicad_pcb" => {
            let text = table::decode_text(bytes);
            let parsed = kicad::parse_kicad_pcb(&text)?;
            Ok(staged_from_eda(parsed, "kicad_pcb", original_name, suggested))
        }
        "kicad_sch" => {
            let text = table::decode_text(bytes);
            let parsed = kicad::parse_kicad_sch(&text)?;
            Ok(staged_from_eda(parsed, "kicad_sch", original_name, suggested))
        }
        "kicad_pro" | "kicad_prl" | "kicad_mod" => Err(AppError::bad_request(
            "INVALID_FILE",
            "请上传 .kicad_sch / .kicad_pcb 文件，或将整个 KiCad 工程目录打包为 .zip 后导入",
        )),
        "kicad_sch_bak" | "kicad_pcb_bak" | "bak" => Err(AppError::bad_request(
            "INVALID_FILE",
            "不支持备份文件（.bak），请上传 .kicad_sch / .kicad_pcb / .zip",
        )),
        "schdoc" => {
            let parsed = altium::parse_altium_schdoc(bytes)?;
            Ok(staged_from_eda(
                parsed,
                "altium_schdoc",
                original_name,
                suggested,
            ))
        }
        "pcbdoc" => match altium::parse_altium_pcbdoc(bytes) {
            Ok(parsed) => Ok(staged_from_eda(
                parsed,
                "altium_pcbdoc",
                original_name,
                suggested,
            )),
            Err(err) if err.code == "UNSUPPORTED_ALTIUM_PCBDOC" => {
                convert_via_kicad_cli("pcb", "altium_pcbdoc", &original_name, &suggested, bytes)
                    .map_err(|ce| {
                        if ce.code == "KICAD_CLI_NOT_CONFIGURED" {
                            err
                        } else {
                            ce
                        }
                    })
            }
            Err(err) => Err(err),
        },
        "prjpcb" => Err(AppError::bad_request(
            "INVALID_FILE",
            "请上传 .SchDoc / .PcbDoc 文件，或将整个 Altium 工程目录打包为 .zip 后导入",
        )),
        "sch" => {
            let text = table::decode_text(bytes);
            if looks_like_eagle_xml(&text) {
                let parsed = eagle::parse_eagle_sch(&text)?;
                return Ok(staged_from_eda(
                    parsed,
                    "eagle_sch",
                    original_name,
                    suggested,
                ));
            }
            let trimmed = text.trim_start_matches('\u{feff}').trim_start();
            if trimmed.starts_with("EESchema Schematic File") {
                return native(trimmed, "kicad_legacy");
            }
            if trimmed.starts_with("v ") && trimmed.lines().any(|s| s.starts_with("C ")) {
                return native(trimmed, "geda_sch");
            }
            convert_via_kicad_cli("sch", "pads_sch", &original_name, &suggested, bytes)
        }
        "brd" => {
            let text = table::decode_text(bytes);
            if looks_like_eagle_xml(&text) {
                let parsed = eagle::parse_eagle_brd(&text)?;
                return Ok(staged_from_eda(
                    parsed,
                    "eagle_brd",
                    original_name,
                    suggested,
                ));
            }
            convert_via_kicad_cli("pcb", "allegro_brd", &original_name, &suggested, bytes)
        }
        "asc" | "ltspice" => {
            let text = table::decode_text(bytes);
            if text.trim_start().starts_with("Version ") && text.lines().any(|s| s.starts_with("SYMBOL ")) {
                return native(&text, "ltspice_sch");
            }
            if let Some(result) = sniff_text_eda(&text, &original_name, &suggested) {
                return result;
            }
            // PADS ASCII 是 PCB；LTspice .asc 是原理图，先按 PCB 转换，失败再按原理图尝试
            match convert_via_kicad_cli("pcb", "pads_ascii", &original_name, &suggested, bytes) {
                Ok(staged) => Ok(staged),
                Err(first) if first.code == "CONVERT_FAILED" || first.code == "NO_VALID_ROWS" => {
                    convert_via_kicad_cli("sch", "ltspice_sch", &original_name, &suggested, bytes)
                        .map_err(|second| {
                            if second.code == "KICAD_CLI_NOT_CONFIGURED" {
                                first
                            } else {
                                second
                            }
                        })
                }
                Err(err) => Err(err),
            }
        }
        other => {
            if let Some((detected_format, kind)) = kicad_cli::format_for_extension(other) {
                return convert_via_kicad_cli(
                    kind,
                    detected_format,
                    &original_name,
                    &suggested,
                    bytes,
                );
            }
            parse_unknown_format(bytes, &original_name, &suggested)
        }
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
        has_board_model: false,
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
        has_board_model: staged.board_model.is_some(),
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
    for asset in &staged.blobs {
        staging::save_asset_blob(cfg, &token, &asset.key, &asset.data)?;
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
