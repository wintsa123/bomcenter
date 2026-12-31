//! 表格式 BOM（CSV / XLSX / XLS / XLSB / ODS）解析、表头探测、列映射与行归一化。
//!
//! 预览与提交共用同一套 [`analyze_table`] / [`normalize_data`]，保证“预览看到的”
//! 与“提交入库的”一致。

use crate::api_types::{ColumnMapping, ImportWarning, PreviewRow, PreviewStats};
use crate::domain::{attr, category, dedupe, designator};
use crate::error::AppError;
use crate::import::staging::{SheetData, TableData};
use crate::import::warning;
use calamine::{Data, Reader};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::OnceLock;

pub const MAX_SHEET_ROWS: usize = 20_000;
pub const MAX_SHEET_COLS: usize = 100;
pub const MAX_SHEETS: usize = 20;
pub const MAX_HEADER_SCAN_ROWS: usize = 10;
pub const PREVIEW_ROW_LIMIT: usize = 20;
/// qty 允许的范围（与提交阶段一致）。
pub const MAX_QTY: i64 = 1_000_000;

// ---------------------------------------------------------------------------
// 错误辅助
// ---------------------------------------------------------------------------

pub fn too_many_rows() -> AppError {
    AppError::bad_request(
        "TOO_MANY_ROWS",
        format!("工作表行数超过上限（{MAX_SHEET_ROWS} 行）"),
    )
}

pub fn too_many_cols() -> AppError {
    AppError::bad_request(
        "TOO_MANY_COLUMNS",
        format!("工作表列数超过上限（{MAX_SHEET_COLS} 列）"),
    )
}

pub fn too_many_sheets() -> AppError {
    AppError::bad_request(
        "TOO_MANY_SHEETS",
        format!("工作表数量超过上限（{MAX_SHEETS} 张）"),
    )
}

// ---------------------------------------------------------------------------
// 文本解码与 CSV
// ---------------------------------------------------------------------------

/// 解码文本字节：UTF-8（可带 BOM）严格优先；失败时用 chardetng 探测编码，
/// 中文场景优先按 GB18030（GBK 超集）解码，最后回退到探测结果/UTF-8 有损。
pub fn decode_text(bytes: &[u8]) -> String {
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(body) {
        return s.to_string();
    }
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    let guessed = detector.guess(None, true);
    let preferred = if guessed == encoding_rs::GBK || guessed == encoding_rs::GB18030 {
        encoding_rs::GB18030
    } else {
        guessed
    };
    let (cow, _, had_errors) = preferred.decode(bytes);
    if !had_errors {
        return cow.into_owned();
    }
    // 探测结果解码出错时，再给 GB18030 一次机会（GBK/GB18030 优先），最后有损 UTF-8。
    let (cow, _, had_errors) = encoding_rs::GB18030.decode(bytes);
    if !had_errors {
        return cow.into_owned();
    }
    let (cow, _, _) = encoding_rs::UTF_8.decode(bytes);
    cow.into_owned()
}

/// 按首行统计 `,` / `;` / Tab 出现次数自动判定分隔符，默认逗号。
pub fn detect_delimiter(text: &str) -> u8 {
    let first = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let mut comma = 0usize;
    let mut semicolon = 0usize;
    let mut tab = 0usize;
    for ch in first.chars() {
        match ch {
            ',' => comma += 1,
            ';' => semicolon += 1,
            '\t' => tab += 1,
            _ => {}
        }
    }
    // 并列时保持优先级：逗号 > 分号 > Tab。
    if comma >= semicolon && comma >= tab && comma > 0 {
        b','
    } else if semicolon >= tab && semicolon > 0 {
        b';'
    } else if tab > 0 {
        b'\t'
    } else {
        b','
    }
}

/// 解析 CSV 字节为单表（工作表名固定 `Sheet1`）。
pub fn parse_csv(bytes: &[u8]) -> Result<TableData, AppError> {
    let text = decode_text(bytes);
    let delimiter = detect_delimiter(&text);
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(text.as_bytes());
    let mut rows: Vec<Vec<String>> = Vec::new();
    for record in reader.records() {
        let record = record
            .map_err(|e| AppError::bad_request("INVALID_FILE", format!("CSV 解析失败：{e}")))?;
        rows.push(record.iter().map(|s| s.to_string()).collect());
        if rows.len() > MAX_SHEET_ROWS {
            return Err(too_many_rows());
        }
    }
    validate_rows_dims(&rows)?;
    Ok(TableData {
        sheets: vec![SheetData {
            name: "Sheet1".to_string(),
            rows,
        }],
    })
}

/// 校验表格尺寸限制（行数 <=20000、列数 <=100）。
pub fn validate_rows_dims(rows: &[Vec<String>]) -> Result<(), AppError> {
    if rows.len() > MAX_SHEET_ROWS {
        return Err(too_many_rows());
    }
    let width = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if width > MAX_SHEET_COLS {
        return Err(too_many_cols());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 工作簿（calamine）
// ---------------------------------------------------------------------------

fn cell_to_string(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(v) => v.to_string(),
        Data::Float(v) => {
            if v.is_finite() && v.fract() == 0.0 && v.abs() < 9_007_199_254_740_992.0 {
                format!("{:.0}", v)
            } else {
                v.to_string()
            }
        }
        Data::Bool(b) => {
            if *b {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        Data::DateTime(dt) => dt.to_string(),
        Data::DateTimeIso(s) => s.clone(),
        Data::DurationIso(s) => s.clone(),
        Data::Error(_) => String::new(),
    }
}

/// 使用 calamine 内存解析 XLSX / XLS / XLSB / ODS（不落盘）。
pub fn parse_workbook_bytes(bytes: &[u8]) -> Result<TableData, AppError> {
    let cursor = Cursor::new(bytes.to_vec());
    let mut workbook = calamine::open_workbook_auto_from_rs(cursor)
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("无法解析表格文件：{e}")))?;
    let names = workbook.sheet_names();
    if names.is_empty() {
        return Err(AppError::bad_request("INVALID_FILE", "表格文件中没有工作表"));
    }
    if names.len() > MAX_SHEETS {
        return Err(too_many_sheets());
    }
    let mut sheets = Vec::with_capacity(names.len());
    for name in names {
        let range = workbook
            .worksheet_range(&name)
            .map_err(|e| AppError::bad_request("INVALID_FILE", format!("读取工作表“{name}”失败：{e}")))?;
        let (height, width) = range.get_size();
        if height > MAX_SHEET_ROWS {
            return Err(too_many_rows());
        }
        if width > MAX_SHEET_COLS {
            return Err(too_many_cols());
        }
        let mut rows: Vec<Vec<String>> = Vec::with_capacity(height);
        for row in range.rows() {
            rows.push(row.iter().map(cell_to_string).collect());
        }
        sheets.push(SheetData { name, rows });
    }
    Ok(TableData { sheets })
}

// ---------------------------------------------------------------------------
// 表头别名与映射
// ---------------------------------------------------------------------------

/// 各字段的别名列表，按优先级从高到低排列（同名列命中多个别名时取优先级高的列）。
pub const FIELD_ALIASES: [(&str, &[&str]); 14] = [
    (
        "designator",
        &[
            "位号",
            "Designator",
            "RefDes",
            "Reference",
            "Designator(RefDes)",
            "位号(RefDes)",
            "位号(Designators)",
            "Designators",
            "Reference Designator",
            "Reference Designators",
            "Ref",
            "Refs",
            "Part Reference",
            "Part Reference Designator",
            "Design Item ID",
        ],
    ),
    (
        "qty",
        &[
            "数量",
            "用量",
            "Qty",
            "Quantity",
            "单片用量",
            "数量(PCS)",
            "Qty Per Board",
            "Quantity Per Board",
            "Quantity Required",
            "QTY",
            "数量(个)",
        ],
    ),
    (
        "value",
        &[
            "数值或型号",
            "Value",
            "数值",
            "Comment",
            "参数",
            "型号值",
            "Value/Type",
            "Value Comment",
            "Component Value",
        ],
    ),
    (
        "package",
        &[
            "封装",
            "Footprint",
            "Package",
            "封装规格",
            "PCB Footprint",
            "Footprint Name",
            "Package Name",
            "Case",
            "封装/规格",
        ],
    ),
    (
        "mpn",
        &[
            "厂家型号",
            "制造商型号",
            "MPN",
            "Manufacturer Part",
            "Manufacturer Part Number",
            "型号",
            "Mfr Part",
            "Mfr Part Number",
            "Manufacturer Part No",
            "Part Number",
            "PartNumber",
            "Device Name",
        ],
    ),
    (
        "manufacturer",
        &[
            "厂家",
            "品牌",
            "Manufacturer",
            "Brand",
            "制造商",
            "Mfr",
            "Manufacturer Name",
            "Company",
        ],
    ),
    (
        "supplier",
        &["供应商", "Supplier", "Supplier Name", "Vendor", "供货商"],
    ),
    (
        "supplier_part",
        &[
            "立创料号",
            "立创编码",
            "供应商料号",
            "Supplier Part",
            "LCSC Part",
            "LCSC",
            "商品编号",
            "Supplier Part Number",
            "Supplier Part Number 1",
            "Supplier Part #",
            "Supplier Part 1",
            "Supplier 1",
            "LCSC Part #",
            "LCSC Part Number",
            "LCSC Part No",
            "JLCPCB Part #",
            "JLC Part",
            "JLC Part #",
            "立创商城料号",
            "立创商城编号",
        ],
    ),
    (
        "assembly",
        &["装配", "Assembly", "贴片状态", "Assembly Variant", "Layer", "Side"],
    ),
    (
        "confirm_status",
        &["确认状态", "状态", "Status", "Confirm", "Confirmed"],
    ),
    (
        "note",
        &["备注", "Remark", "Notes", "Note", "Remarks", "Comment (Note)"],
    ),
    (
        "description",
        &["描述", "Description", "规格描述", "Part Description", "Comment Description"],
    ),
    (
        "datasheet_url",
        &[
            "数据手册",
            "Datasheet",
            "数据手册链接",
            "Datasheet URL",
            "Datasheet Link",
            "Datasheet Link 1",
            "Datasheet 1",
        ],
    ),
    (
        "category",
        &["分类", "类别", "Category", "Component Type", "Part Type", "Type"],
    ),
];

/// 默认不映射、不转属性的列（规范化后）。
pub const IGNORE_HEADERS: [&str; 5] = ["序号", "no", "no.", "编号", "index"];

/// 表头规范化：去首尾空白/BOM、转小写、去除所有空白、统一全角括号/冒号/星号，
/// 并去掉末尾的 `:` / `*`（常见于必填标记）。
pub fn normalize_header(header: &str) -> String {
    let mut out = String::with_capacity(header.len());
    for ch in header.trim().trim_start_matches('\u{feff}').chars() {
        if ch.is_whitespace() {
            continue;
        }
        let mapped = match ch {
            '（' => '(',
            '）' => ')',
            '：' => ':',
            '＊' => '*',
            other => other.to_ascii_lowercase(),
        };
        out.push(mapped);
    }
    out.trim_end_matches([':', '*']).to_string()
}

fn alias_table() -> &'static HashMap<String, (&'static str, usize)> {
    static TABLE: OnceLock<HashMap<String, (&'static str, usize)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map = HashMap::new();
        for (field, aliases) in FIELD_ALIASES {
            for (rank, alias) in aliases.iter().enumerate() {
                map.entry(normalize_header(alias)).or_insert((field, rank));
            }
        }
        map
    })
}

/// 表头是否命中某个字段别名；返回 (字段名, 别名优先级)。
pub fn match_alias(header: &str) -> Option<(&'static str, usize)> {
    let normalized = normalize_header(header);
    if normalized.is_empty() {
        return None;
    }
    alias_table().get(&normalized).copied()
}

/// 表头是否属于“忽略列”。
pub fn is_ignored_header(header: &str) -> bool {
    let normalized = normalize_header(header);
    IGNORE_HEADERS.contains(&normalized.as_str())
}

fn set_mapping_field(mapping: &mut ColumnMapping, field: &str, index: usize) {
    match field {
        "designator" => mapping.designator = Some(index),
        "qty" => mapping.qty = Some(index),
        "value" => mapping.value = Some(index),
        "package" => mapping.package = Some(index),
        "mpn" => mapping.mpn = Some(index),
        "manufacturer" => mapping.manufacturer = Some(index),
        "supplier" => mapping.supplier = Some(index),
        "supplier_part" => mapping.supplier_part = Some(index),
        "assembly" => mapping.assembly = Some(index),
        "confirm_status" => mapping.confirm_status = Some(index),
        "note" => mapping.note = Some(index),
        "description" => mapping.description = Some(index),
        "datasheet_url" => mapping.datasheet_url = Some(index),
        "category" => mapping.category = Some(index),
        _ => {}
    }
}

/// 按表头别名建议列映射：同一字段有多个候选列时取别名优先级最高者，并列取更靠前的列。
pub fn suggest_mapping(headers: &[String]) -> ColumnMapping {
    let mut best: HashMap<&'static str, (usize, usize)> = HashMap::new();
    for (index, header) in headers.iter().enumerate() {
        if let Some((field, rank)) = match_alias(header) {
            match best.get(field) {
                Some(&(best_rank, _)) if best_rank <= rank => {}
                _ => {
                    best.insert(field, (rank, index));
                }
            }
        }
    }
    let mut mapping = ColumnMapping::default();
    for (field, (_, index)) in best {
        set_mapping_field(&mut mapping, field, index);
    }
    mapping
}

/// 校验映射中的列索引都在表头范围内。
pub fn validate_mapping(mapping: &ColumnMapping, headers_len: usize) -> Result<(), AppError> {
    let used = mapping.used_columns();
    if let Some(bad) = used.iter().find(|c| **c >= headers_len) {
        return Err(AppError::bad_request(
            "INVALID_MAPPING",
            format!("映射引用了不存在的列（索引 {bad}，共 {headers_len} 列）"),
        ));
    }
    Ok(())
}

/// 校验属性列索引都在表头范围内。
pub fn validate_attribute_columns(
    columns: &[usize],
    headers_len: usize,
) -> Result<(), AppError> {
    if let Some(bad) = columns.iter().find(|c| **c >= headers_len) {
        return Err(AppError::bad_request(
            "INVALID_MAPPING",
            format!("属性列引用了不存在的列（索引 {bad}，共 {headers_len} 列）"),
        ));
    }
    Ok(())
}

/// 缺省属性列：所有未被 mapping 使用、且不是忽略列、表头非空的列。
pub fn default_attribute_columns(headers: &[String], mapping: &ColumnMapping) -> Vec<usize> {
    let used: HashSet<usize> = mapping.used_columns().into_iter().collect();
    (0..headers.len())
        .filter(|index| {
            let header = headers[*index].trim();
            !header.is_empty() && !used.contains(index) && !is_ignored_header(header)
        })
        .collect()
}

/// 在前 10 个非空行中按别名命中数选择表头行；至少命中 1 个别名，
/// 否则回退到第 0 个非空行（无任何非空行时为 0）。
pub fn detect_header_row(rows: &[Vec<String>]) -> usize {
    let mut first_non_empty: Option<usize> = None;
    let mut best: Option<(usize, usize)> = None; // (命中数, 行索引)
    let mut examined = 0usize;
    for (index, row) in rows.iter().enumerate() {
        if row.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        if first_non_empty.is_none() {
            first_non_empty = Some(index);
        }
        if examined >= MAX_HEADER_SCAN_ROWS {
            break;
        }
        examined += 1;
        let hits = row
            .iter()
            .filter(|cell| match_alias(cell).is_some())
            .count();
        if hits > 0 {
            match best {
                Some((best_hits, _)) if best_hits >= hits => {}
                _ => best = Some((hits, index)),
            }
        }
    }
    match best {
        Some((_, index)) => index,
        None => first_non_empty.unwrap_or(0),
    }
}

pub fn table_width(rows: &[Vec<String>]) -> usize {
    rows.iter().map(|row| row.len()).max().unwrap_or(0)
}

fn build_headers(row: &[String], width: usize) -> Vec<String> {
    (0..width)
        .map(|index| {
            row.get(index)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 行归一化（预览与提交共用）
// ---------------------------------------------------------------------------

/// 解析数量文本：去空白、去掉 pcs/个 等后缀，支持 `3.0` 视作 3。
/// 返回 None 表示非法；范围校验由调用方完成。
pub fn parse_qty(raw: &str) -> Option<i64> {
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty() {
        return None;
    }
    let mut number = compact.as_str();
    let lower = compact.to_lowercase();
    for suffix in ["pcs", "个", "只", "片", "颗"] {
        if lower.ends_with(suffix) {
            if let Some(stripped) = compact.get(..compact.len() - suffix.len()) {
                number = stripped;
                break;
            }
        }
    }
    if number.is_empty() {
        return None;
    }
    if let Ok(value) = number.parse::<i64>() {
        return Some(value);
    }
    if let Ok(value) = number.parse::<f64>() {
        if value.is_finite()
            && value.fract() == 0.0
            && value >= 0.0
            && value <= 9_007_199_254_740_992.0
        {
            return Some(value as i64);
        }
    }
    None
}

fn first_column_is_summary(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    lower.contains("合计")
        || lower.contains("总计")
        || lower.contains("小计")
        || lower.contains("total")
        || lower.contains("subtotal")
}

fn cell_at<'a>(row: &'a [String], index: Option<usize>) -> &'a str {
    index
        .and_then(|i| row.get(i))
        .map(|s| s.as_str())
        .unwrap_or("")
}

/// 候选身份：supplier_part 优先，其次 mpn+package，其次 value+package+manufacturer，
/// 否则每行独立（用于 groups 统计与 JLC 同型号合并）。
pub fn candidate_identity(row: &PreviewRow) -> String {
    let supplier_part = dedupe::normalize_supplier_part(&row.supplier_part);
    if !supplier_part.is_empty() {
        return format!("lcsc:{supplier_part}");
    }
    let mpn = dedupe::normalize_text(&row.mpn).to_lowercase();
    let package = dedupe::normalize_text(&row.package).to_lowercase();
    if !mpn.is_empty() {
        return format!("mpn:{mpn}|{package}");
    }
    let value = dedupe::normalize_text(&row.value).to_lowercase();
    let manufacturer = dedupe::normalize_text(&row.manufacturer).to_lowercase();
    if !value.is_empty() {
        return format!("val:{value}|{package}|{manufacturer}");
    }
    format!("solo:{}", row.row)
}

/// 把两串位号合并：展开、去重、自然排序。
pub fn merge_designators(a: &str, b: &str) -> String {
    let mut all = designator::parse_designators(a);
    all.extend(designator::parse_designators(b));
    all.sort_by(|x, y| designator::natural_cmp(x, y));
    all.dedup();
    all.join(",")
}

/// 合并备注：以中文分号 `；` 分隔、去空、去重保序。
pub fn merge_notes(existing: &str, incoming: &str) -> String {
    let mut parts: Vec<String> = existing
        .split('；')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    for part in incoming.split('；').map(|s| s.trim()) {
        if part.is_empty() {
            continue;
        }
        if !parts.iter().any(|p| p == part) {
            parts.push(part.to_string());
        }
    }
    parts.join("；")
}

/// 属性值是否视为空（提交阶段过滤空值 / `-` / `N/A`）。
pub fn is_blank_attr_value(value: &str) -> bool {
    let t = value.trim();
    t.is_empty()
        || t == "-"
        || t == "—"
        || t == "--"
        || t.eq_ignore_ascii_case("n/a")
        || t.eq_ignore_ascii_case("na")
}

/// 归一化结果。
#[derive(Debug, Clone, Default)]
pub struct NormalizeResult {
    pub rows: Vec<PreviewRow>,
    pub warnings: Vec<ImportWarning>,
}

/// 把数据行（表头行之后的原始行）按映射与属性列归一化为 PreviewRow。
///
/// `row`（以及 warning 的 `row`）采用逻辑数据行号：表头后第 1 行为 1，依次递增；
/// 被跳过的空行/汇总行同样占号，保证编号稳定一致。
pub fn normalize_data(
    headers: &[String],
    data_rows: &[Vec<String>],
    mapping: &ColumnMapping,
    attribute_columns: &[usize],
) -> NormalizeResult {
    let mut rows: Vec<PreviewRow> = Vec::new();
    let mut warnings: Vec<ImportWarning> = Vec::new();
    // 单类提示最多保留 200 条，超出部分合并为一条汇总提示，避免超大表刷屏。
    const MAX_WARNINGS_PER_CODE: usize = 200;
    let mut warn_counts: HashMap<&'static str, usize> = HashMap::new();
    let mut warn_overflow: usize = 0;
    let mut push_warn = |warnings: &mut Vec<ImportWarning>,
                         row: usize,
                         code: &'static str,
                         message: String| {
        let count = warn_counts.entry(code).or_insert(0);
        if *count >= MAX_WARNINGS_PER_CODE {
            warn_overflow += 1;
            return;
        }
        *count += 1;
        warnings.push(warning(Some(row), "warn", code, message));
    };

    for (position, source_row) in data_rows.iter().enumerate() {
        let row_no = position + 1;
        if source_row.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        let designator_raw = cell_at(source_row, mapping.designator).trim();
        let qty_raw = cell_at(source_row, mapping.qty).trim();
        let value = cell_at(source_row, mapping.value).trim().to_string();
        let package = cell_at(source_row, mapping.package).trim().to_string();
        let mpn = cell_at(source_row, mapping.mpn).trim().to_string();
        let manufacturer = cell_at(source_row, mapping.manufacturer).trim().to_string();
        let supplier = cell_at(source_row, mapping.supplier).trim().to_string();
        let supplier_part_raw = cell_at(source_row, mapping.supplier_part).trim();
        let assembly = cell_at(source_row, mapping.assembly).trim().to_string();
        let confirm_status = cell_at(source_row, mapping.confirm_status).trim().to_string();
        let note = cell_at(source_row, mapping.note).trim().to_string();
        let description = cell_at(source_row, mapping.description).trim().to_string();
        let datasheet_url = cell_at(source_row, mapping.datasheet_url).trim().to_string();
        let category_raw = cell_at(source_row, mapping.category).trim();

        // 跳过汇总行：位号与数值都空，或首列是“合计/总计/小计/Total/Subtotal”。
        // 汇总行以首列关键字为准（不再要求数量为空），避免把“合计”导入成位号。
        let first_col = source_row
            .first()
            .map(|s| s.trim())
            .unwrap_or_default();
        if (designator_raw.is_empty() && value.is_empty()) || first_column_is_summary(first_col) {
            continue;
        }

        // 位号规范化与数量。
        let designators = designator::normalize_designators(designator_raw);
        let designator_count = designator::count_designators(designator_raw);
        let qty_parsed = if qty_raw.is_empty() {
            None
        } else {
            parse_qty(qty_raw).filter(|q| (0..=MAX_QTY).contains(q))
        };
        let qty_invalid_text = !qty_raw.is_empty() && qty_parsed.is_none();
        let qty = match qty_parsed {
            Some(q) => {
                if designator_count > 0 && q as usize != designator_count {
                    push_warn(
                        &mut warnings,
                        row_no,
                        "QTY_MISMATCH",
                        format!("数量 {q} 与位号个数 {designator_count} 不一致，以数量列为准"),
                    );
                }
                q
            }
            None => {
                if qty_invalid_text {
                    push_warn(
                        &mut warnings,
                        row_no,
                        "QTY_INVALID",
                        format!(
                            "数量“{qty_raw}”无法解析，已按位号个数 {} 处理",
                            designator_count.max(1)
                        ),
                    );
                }
                if designator_count > 0 {
                    designator_count as i64
                } else {
                    1
                }
            }
        };
        if designator_raw.is_empty() {
            push_warn(
                &mut warnings,
                row_no,
                "MISSING_DESIGNATOR",
                "该行缺少位号".to_string(),
            );
        }
        if qty_raw.is_empty() && designator_count == 0 {
            push_warn(
                &mut warnings,
                row_no,
                "QTY_MISSING",
                "数量与位号均缺失，数量按 1 处理".to_string(),
            );
        }

        let supplier_part = dedupe::normalize_supplier_part(supplier_part_raw);

        // 分类推断：显式分类列 → 位号 → value/description 文本 → 默认分类。
        let explicit_category = if category_raw.is_empty() {
            None
        } else {
            Some(category_raw)
        };
        let category_name = category::infer_category(
            explicit_category,
            &[],
            &designators,
            &format!("{value} {description}"),
        );

        // 属性：先取属性列，再从 value/description 文本中补充缺失项。
        let attributes = build_row_attributes(
            source_row,
            headers,
            attribute_columns,
            &value,
            &description,
            false,
        );

        let mut row = PreviewRow::empty(row_no);
        row.designators = designators;
        row.qty = qty;
        row.value = value;
        row.package = package;
        row.mpn = mpn;
        row.manufacturer = manufacturer;
        row.supplier = supplier;
        row.supplier_part = supplier_part;
        row.assembly = assembly;
        row.confirm_status = confirm_status;
        row.note = note;
        row.description = description;
        row.datasheet_url = datasheet_url;
        row.category = category_name.to_string();
        row.attributes = attributes;
        rows.push(row);
    }
    if warn_overflow > 0 {
        warnings.push(warning(
            None,
            "info",
            "WARNINGS_TRUNCATED",
            format!("另有 {warn_overflow} 条同类提示因数量过多未列出"),
        ));
    }

    NormalizeResult { rows, warnings }
}

/// 从属性列 + value/description 文本中构建 BTreeMap<显示标签, 值>。
///
/// - 属性列标签统一走 `attr_spec(label).label`（内置用中文规范名，未知保留原表头）；
/// - 文本抽取只补充尚未存在的同 key 属性，不覆盖已有值；
/// - `filter_junk=true` 时过滤 `-` / `N/A` 等占位值（提交阶段使用）。
fn build_row_attributes(
    row: &[String],
    headers: &[String],
    attribute_columns: &[usize],
    value: &str,
    description: &str,
    filter_junk: bool,
) -> std::collections::BTreeMap<String, String> {
    let mut attributes: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    let mut seen_keys: HashSet<String> = HashSet::new();

    for &column in attribute_columns {
        let Some(header) = headers.get(column) else {
            continue;
        };
        let label = header.trim();
        if label.is_empty() {
            continue;
        }
        let Some(raw) = row.get(column) else {
            continue;
        };
        let text = raw.trim();
        if text.is_empty() {
            continue;
        }
        if filter_junk && is_blank_attr_value(text) {
            continue;
        }
        let spec = attr::attr_spec(label);
        if !seen_keys.insert(spec.key.clone()) {
            continue;
        }
        let display = if spec.label.is_empty() {
            label.to_string()
        } else {
            spec.label.clone()
        };
        attributes.entry(display).or_insert_with(|| text.to_string());
    }

    supplement_extracted_attributes(&mut attributes, &mut seen_keys, value, description, filter_junk);
    attributes
}

/// 从 `value` / `description` 文本抽取内置属性并补充到 attributes：
/// 仅在 `seen_keys` 中尚不存在同 key 时插入，不覆盖已有属性。
pub fn supplement_extracted_attributes(
    attributes: &mut std::collections::BTreeMap<String, String>,
    seen_keys: &mut HashSet<String>,
    value: &str,
    description: &str,
    filter_junk: bool,
) {
    let mut supplement = |spec: attr::AttrSpec, text: String| {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if filter_junk && is_blank_attr_value(text) {
            return;
        }
        if seen_keys.insert(spec.key.clone()) {
            let display = if spec.label.is_empty() {
                spec.key.clone()
            } else {
                spec.label.clone()
            };
            attributes.entry(display).or_insert_with(|| text.to_string());
        }
    };
    for (spec, text) in attr::extract_from_text(value) {
        supplement(spec, text);
    }
    for (spec, text) in attr::extract_from_text(description) {
        supplement(spec, text);
    }
    for (spec, text) in attr::extract_from_description(description) {
        supplement(spec, text);
    }
}

/// 对一批行计算预览统计。
pub fn compute_stats(rows: &[PreviewRow]) -> PreviewStats {
    let mut groups: HashSet<String> = HashSet::new();
    let mut designators: HashSet<String> = HashSet::new();
    let mut total_qty: i64 = 0;
    for row in rows {
        groups.insert(candidate_identity(row));
        for designator in designator::parse_designators(&row.designators) {
            designators.insert(designator);
        }
        total_qty += row.qty;
    }
    PreviewStats {
        row_count: rows.len(),
        groups: groups.len(),
        designator_count: designators.len(),
        total_qty,
    }
}

// ---------------------------------------------------------------------------
// 表格分析（预览 / 提交共用）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct AnalyzedTable {
    pub sheets: Vec<String>,
    pub sheet: String,
    pub header_row: usize,
    pub headers: Vec<String>,
    pub mapping: ColumnMapping,
    pub attribute_columns: Vec<usize>,
    pub rows: Vec<PreviewRow>,
    pub warnings: Vec<ImportWarning>,
    pub stats: PreviewStats,
}

fn select_sheet<'a>(table: &'a TableData, sheet: Option<&str>) -> Result<&'a SheetData, AppError> {
    match sheet {
        Some(name) => {
            let wanted = name.trim();
            table
                .sheets
                .iter()
                .find(|s| s.name == wanted)
                .ok_or_else(|| {
                    AppError::bad_request("INVALID_SHEET", format!("工作表“{wanted}”不存在"))
                })
        }
        None => table
            .sheets
            .first()
            .ok_or_else(|| AppError::bad_request("INVALID_FILE", "表格文件中没有工作表")),
    }
}

fn invalid_header_row(header_row: usize, total_rows: usize) -> AppError {
    AppError::bad_request(
        "INVALID_HEADER_ROW",
        format!("header_row {header_row} 超出范围（共 {total_rows} 行）"),
    )
}

/// 解析表格：选择工作表、确定表头行、校验/建议映射与属性列、归一化全部数据行。
///
/// 所有请求覆盖项（sheet / header_row / mapping / attribute_columns）为 None 时使用默认值。
pub fn analyze_table(
    table: &TableData,
    sheet: Option<&str>,
    header_row: Option<usize>,
    mapping: Option<&ColumnMapping>,
    attribute_columns: Option<&[usize]>,
) -> Result<AnalyzedTable, AppError> {
    let sheet_data = select_sheet(table, sheet)?;
    let source_rows = &sheet_data.rows;
    validate_rows_dims(source_rows)?;
    let width = table_width(source_rows);

    let header = match header_row {
        Some(requested) => {
            if requested >= source_rows.len() {
                return Err(invalid_header_row(requested, source_rows.len()));
            }
            requested
        }
        None => {
            if source_rows.is_empty() {
                0
            } else {
                detect_header_row(source_rows)
            }
        }
    };
    let headers = if source_rows.is_empty() {
        Vec::new()
    } else {
        build_headers(&source_rows[header], width)
    };
    let data_rows: &[Vec<String>] = if source_rows.is_empty() || header + 1 >= source_rows.len() {
        &[]
    } else {
        &source_rows[header + 1..]
    };

    let mapping = match mapping {
        Some(custom) => {
            validate_mapping(custom, headers.len())?;
            custom.clone()
        }
        None => suggest_mapping(&headers),
    };
    let attribute_columns = match attribute_columns {
        Some(custom) => {
            validate_attribute_columns(custom, headers.len())?;
            let mut deduped: Vec<usize> = Vec::with_capacity(custom.len());
            for &column in custom {
                if !deduped.contains(&column) {
                    deduped.push(column);
                }
            }
            deduped
        }
        None => default_attribute_columns(&headers, &mapping),
    };

    let normalized = normalize_data(&headers, data_rows, &mapping, &attribute_columns);
    let stats = compute_stats(&normalized.rows);
    Ok(AnalyzedTable {
        sheets: table.sheets.iter().map(|s| s.name.clone()).collect(),
        sheet: sheet_data.name.clone(),
        header_row: header,
        headers,
        mapping,
        attribute_columns,
        rows: normalized.rows,
        warnings: normalized.warnings,
        stats,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delimiter_auto_detect() {
        assert_eq!(detect_delimiter("a,b,c\n1,2,3"), b',');
        assert_eq!(detect_delimiter("a;b;c\n1;2;3"), b';');
        assert_eq!(detect_delimiter("a\tb\tc\n1\t2\t3"), b'\t');
        assert_eq!(detect_delimiter("single\nline"), b',');
    }

    #[test]
    fn qty_parser_handles_suffix_and_float() {
        assert_eq!(parse_qty("3"), Some(3));
        assert_eq!(parse_qty(" 3 pcs "), Some(3));
        assert_eq!(parse_qty("4PCS"), Some(4));
        assert_eq!(parse_qty("2个"), Some(2));
        assert_eq!(parse_qty("3.0"), Some(3));
        assert_eq!(parse_qty("3.5"), None);
        assert_eq!(parse_qty("abc"), None);
        assert_eq!(parse_qty(""), None);
    }

    #[test]
    fn header_aliases_and_ignore() {
        assert_eq!(match_alias("位号").unwrap().0, "designator");
        assert_eq!(match_alias(" Designator(RefDes) ").unwrap().0, "designator");
        assert_eq!(match_alias("数量(PCS)").unwrap().0, "qty");
        assert_eq!(match_alias("数值或型号").unwrap().0, "value");
        assert_eq!(match_alias("厂家型号").unwrap().0, "mpn");
        assert_eq!(match_alias("Manufacturer Part").unwrap().0, "mpn");
        assert_eq!(match_alias("立创料号").unwrap().0, "supplier_part");
        assert!(match_alias("序号").is_none());
        assert!(is_ignored_header("No."));
        assert!(is_ignored_header("序号"));
        assert!(is_ignored_header("No")); // "No" 规范化为 "no"，命中忽略
        assert_eq!(normalize_header("Designator (RefDes)"), "designator(refdes)");
    }

    #[test]
    fn header_detection_scans_first_ten_non_empty_rows() {
        let rows = vec![
            vec!["BOM Title".to_string(), String::new()],
            vec!["序号".to_string(), "位号".to_string()],
            vec!["1".to_string(), "C1".to_string()],
        ];
        assert_eq!(detect_header_row(&rows), 1);
        // 没有任何别名命中 → 第 0 个非空行
        let rows = vec![
            vec!["foo".to_string(), "bar".to_string()],
            vec!["a".to_string(), "b".to_string()],
        ];
        assert_eq!(detect_header_row(&rows), 0);
    }

    #[test]
    fn notes_merge_dedup() {
        assert_eq!(merge_notes("a", "b；a"), "a；b");
        assert_eq!(merge_notes("", ""), "");
    }
}
