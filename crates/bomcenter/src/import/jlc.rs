//! 嘉立创 EDA 专业版工程解析：记录流（`.epru` / `.esch` / `.esch2`）、
//! ZIP 容器（`.epro2` / `.epro` / `.eprj3`）扫描与 BOM 分组。
//!
//! 记录流格式：每行 `{header json}||{body json}|`；`DOCHEAD` 开始新文档。
//! - `DEVICE` 文档里的 `META` 记录提供器件属性（键值对）、tags 与 title；
//! - `SCH_PAGE` 文档里的 `COMPONENT` + `ATTR` 记录提供原理图实例（位号、Device 等）。
//!
//! 合并规则：DEVICE 属性为底，实例 ATTR（非 null/空）覆盖；没有位号或位号含 `?`
//! 的 COMPONENT 跳过；`Add into BOM = no` 的位号跳过并给出 `DNP_SKIPPED` 提示。

use crate::api_types::{ImportWarning, PreviewRow, PreviewStats};
use crate::domain::{attr, category, designator};
use crate::error::AppError;
use crate::import::staging::TableData;
use crate::import::table::{
    decode_text, is_blank_attr_value, parse_workbook_bytes, supplement_extracted_attributes,
};
use crate::import::warning;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor as IoCursor, Read as IoRead, Seek};

pub const MAX_STREAM_LINES: usize = 200_000;
pub const MAX_ZIP_ENTRIES: usize = 500;
pub const MAX_ZIP_UNCOMPRESSED_BYTES: u64 = 200 * 1024 * 1024;
pub const JLC_PREVIEW_LIMIT: usize = 200;
pub const WARNING_PER_CODE_LIMIT: usize = 20;

/// 工程图片资产上限：单张 <= 2MB，总计 <= 12MB，最多 30 张。
pub const MAX_ASSET_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_ASSETS_TOTAL_BYTES: usize = 12 * 1024 * 1024;
pub const MAX_ASSET_COUNT: usize = 30;

/// 从嘉立创工程包中提取的一张图片（原理图页 / PCB 预览图）。
#[derive(Debug, Clone)]
pub struct ExtractedAsset {
    /// 图片在包内的文件名（不含目录），用作暂存 key 与去重标识。
    pub key: String,
    /// schematic | pcb | panel | other
    pub kind: String,
    pub name: String,
    pub doc_uuid: String,
    pub mime: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub data: Vec<u8>,
}

/// 嘉立创工程解析结果（分组后的 BOM 预览行、提示与统计）。
#[derive(Debug, Clone, Default)]
pub struct JlcParsed {
    pub items: Vec<PreviewRow>,
    pub warnings: Vec<ImportWarning>,
    pub stats: PreviewStats,
    /// 工程图片资产（原理图 / PCB 预览图），CSV/Excel 没有。
    pub assets: Vec<ExtractedAsset>,
    /// PCB 3D 模型（JSON 值）；没有 PCB 数据时为 None。
    pub board_model: Option<serde_json::Value>,
}

/// ZIP 容器解析结果：嘉立创工程或内嵌的表格工作簿。
pub enum ZipOutcome {
    Jlc {
        parsed: JlcParsed,
        detected_format: String,
        suggested_project_name: String,
    },
    Table(TableData),
}

// ---------------------------------------------------------------------------
// 记录流解析
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct DeviceMeta {
    attributes: BTreeMap<String, String>,
    tags: Vec<String>,
    title: String,
}

#[derive(Debug, Clone)]
struct ComponentInstance {
    id: String,
    device_name_raw: Option<String>,
    part_id: String,
}

#[derive(Debug, Clone, Default)]
struct PageData {
    uuid: String,
    components: Vec<ComponentInstance>,
    attrs_by_parent: HashMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Default)]
struct RawParse {
    devices: HashMap<String, DeviceMeta>,
    symbols: HashMap<String, HashMap<String, String>>,
    pages: Vec<PageData>,
    bad_lines: usize,
    /// 文档标题：uuid -> (docType, title)。用于把 IMAGE/<uuid>.webp 映射为原理图/PCB。
    doc_titles: HashMap<String, (String, String)>,
    /// 当前 DOCHEAD 的 uuid（META 记录据此归属文档标题）。
    current_doc_uuid: Option<String>,
}

fn value_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn parse_device_meta(body: &Value) -> DeviceMeta {
    let mut meta = DeviceMeta::default();
    if let Some(title) = body.get("title").and_then(|v| v.as_str()) {
        meta.title = title.to_string();
    }
    if let Some(tags) = body.get("tags").and_then(|v| v.as_array()) {
        meta.tags = tags
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
    }
    if let Some(attributes) = body.get("attributes").and_then(|v| v.as_object()) {
        for (key, value) in attributes {
            if let Some(text) = value_to_string(value) {
                meta.attributes.insert(key.clone(), text);
            }
        }
    }
    meta
}

fn parse_stream(stream: &str, state: &mut RawParse) {
    let mut current_page: Option<usize> = None;
    let mut current_device: Option<String> = None;
    let mut symbol = None;
    let mut pin_attrs = HashMap::<(String,String),(String,String)>::new();

    for raw_line in stream.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((head_str, body_str)) = line.split_once("||") else {
            state.bad_lines += 1;
            continue;
        };
        let head: Value = match serde_json::from_str::<Value>(head_str.trim()) {
            Ok(v) if v.is_object() => v,
            _ => {
                state.bad_lines += 1;
                continue;
            }
        };
        let record_type = head.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if record_type.is_empty() {
            state.bad_lines += 1;
            continue;
        }
        let body_text = body_str.trim().trim_end_matches('|').trim();
        let body: Value = if body_text.is_empty() {
            Value::Null
        } else {
            match serde_json::from_str(body_text) {
                Ok(v) => v,
                Err(_) => {
                    state.bad_lines += 1;
                    continue;
                }
            }
        };

        if record_type == "DOCHEAD" {
            let doc_type = body.get("docType").and_then(|v| v.as_str()).unwrap_or("");
            let uuid = body
                .get("uuid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !uuid.is_empty() && !doc_type.is_empty() {
                state
                    .doc_titles
                    .entry(uuid.clone())
                    .or_insert_with(|| (doc_type.to_string(), String::new()));
            }
            state.current_doc_uuid = if uuid.is_empty() {
                None
            } else {
                Some(uuid.clone())
            };
            current_page = None;
            current_device = None;
            symbol = (doc_type == "SYMBOL").then(|| uuid.to_lowercase());
            if doc_type == "SCH_PAGE" {
                state.pages.push(PageData {
                    uuid,
                    components: Vec::new(),
                    attrs_by_parent: HashMap::new(),
                });
                current_page = Some(state.pages.len() - 1);
            } else if doc_type == "DEVICE" {
                current_device = Some(uuid);
            }
            continue;
        }

        // META 记录：文档标题（SCH_PAGE / PCB / PANEL 等），用于图片命名与类型映射。
        if record_type == "META" {
            if let Some(doc_uuid) = state.current_doc_uuid.clone() {
                if let Some(title) = body.get("title").and_then(|v| v.as_str()) {
                    let title = title.trim();
                    if !title.is_empty() {
                        if let Some(entry) = state.doc_titles.get_mut(&doc_uuid) {
                            if entry.1.is_empty() {
                                entry.1 = title.to_string();
                            }
                        }
                    }
                }
            }
        }

        if let Some(id) = &symbol {
            if record_type == "ATTR" {
                if let (Some(parent), Some(text)) = (body["parentId"].as_str(), value_to_string(&body["value"])) {
                    let pair = pin_attrs.entry((id.clone(),parent.to_owned())).or_default();
                    match body["key"].as_str() {
                        Some("Pin Number") => pair.0 = text,
                        Some("Pin Name") => pair.1 = text,
                        _ => {}
                    }
                }
            }
            continue;
        }
        if let Some(device_uuid) = &current_device {
            if record_type == "META" {
                let meta = parse_device_meta(&body);
                state.devices.entry(device_uuid.clone()).or_insert(meta);
            }
            continue;
        }

        let Some(page_index) = current_page else {
            continue;
        };
        let page = &mut state.pages[page_index];
        match record_type {
            "COMPONENT" => {
                let id = head
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let attrs = body.get("attrs");
                let device_name_raw = attrs
                    .and_then(|a| a.get("DeviceName"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let part_id = body
                    .get("partId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                page.components.push(ComponentInstance {
                    id,
                    device_name_raw,
                    part_id,
                });
            }
            "ATTR" => {
                let Some(parent) = body.get("parentId").and_then(|v| v.as_str()) else {
                    continue;
                };
                let Some(key) = body.get("key").and_then(|v| v.as_str()) else {
                    continue;
                };
                let Some(value) = body.get("value") else {
                    continue;
                };
                if value.is_null() {
                    continue;
                }
                let Some(text) = value_to_string(value) else {
                    continue;
                };
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                if key.trim().is_empty() {
                    continue;
                }
                page.attrs_by_parent
                    .entry(parent.to_string())
                    .or_default()
                    .insert(key.to_string(), text.to_string());
            }
            _ => {}
        }
    }
    for ((id,_),(number,name)) in pin_attrs {
        if !number.is_empty() && !name.is_empty() && number != name {
            state.symbols.entry(id).or_default().insert(number,name);
        }
    }
}

#[derive(Debug, Clone, Default)]
struct DeviceNameInfo {
    name: String,
    uuid: String,
}

fn parse_device_name(raw: &str) -> Option<DeviceNameInfo> {
    let parsed: Value = serde_json::from_str(raw).ok()?;
    let object = parsed.as_object()?;
    Some(DeviceNameInfo {
        name: object
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        uuid: object
            .get("uuid")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    })
}

/// 解析嘉立创工程记录流文本（可多个文件拼接成一个切片）并生成 BOM 预览。
pub fn parse_jlc_streams(streams: &[&str]) -> Result<JlcParsed, AppError> {
    let mut parsed = parse_documents(streams)?;
    complete_pcb_assets(&mut parsed);
    Ok(parsed)
}

fn complete_pcb_assets(parsed: &mut JlcParsed) {
    let Some(model) = &parsed.board_model else { return };
    let existing: Vec<_> = parsed.assets.iter().filter(|a| a.kind == "pcb")
        .map(|a| (a.doc_uuid.clone(), a.name.clone())).collect();
    let bytes = parsed.assets.iter().map(|a| a.data.len()).sum();
    parsed.assets.extend(super::pcb_preview::missing(model, &existing, bytes, parsed.assets.len()));
}

fn parse_documents(streams: &[&str]) -> Result<JlcParsed, AppError> {
    let mut total_lines = 0usize;
    for stream in streams {
        total_lines += stream.lines().count();
    }
    if total_lines > MAX_STREAM_LINES {
        return Err(AppError::bad_request(
            "TOO_MANY_LINES",
            format!("嘉立创工程记录流超过行数上限（{MAX_STREAM_LINES} 行）"),
        ));
    }
    if streams.is_empty() {
        return Ok(JlcParsed::default());
    }

    let mut state = RawParse::default();
    for stream in streams {
        parse_stream(stream, &mut state);
    }
    let mut parsed = build_jlc_rows(&state);
    parsed.assets = super::schematic::render(streams);
    parsed.board_model = crate::import::jlc_pcb::parse_jlc_board(streams);
    if let Some(board) = parsed.board_model.as_mut() {
        let attach = |b: &mut Value| {
            let mut functions = HashMap::new();
            for c in b["components"].as_array_mut().into_iter().flatten() {
                let Some(id) = c["device"].take().as_str().map(str::to_lowercase) else {continue};
                let Some(device) = state.devices.get(&id) else {continue};
                let attrs = &device.attributes;
                if let Some(names) = attrs.get("Symbol")
                    .and_then(|v| state.symbols.get(&v.split('|').next()?.to_lowercase())) {
                    if let Some(reference) = c["designator"].as_str() {
                        functions.insert(reference.to_owned(), names);
                    }
                }
                if let Some(code) = attrs.get("Supplier Part") {
                    c["code"] = code.to_ascii_uppercase().into();
                    c["model_id"] = attrs.get("3D Model").and_then(|s|s.split('|').next()).unwrap_or("").into();
                    if let Some(transform) = attrs.get("3D Model Transform") {
                        let values: Vec<_> = transform.split(',').take(9).map(|n|n.trim().parse::<f64>().unwrap_or_default()).collect();
                        if values.len()==9 { c["transform"] = serde_json::json!(values); }
                    }
                }
            }
            let names: Vec<_> = b["pins"].as_array().into_iter().flatten().map(|pin| {
                functions.get(pin[0].as_str()?)?.get(pin[1].as_str()?).map(|s|truncate_chars(s,80))
            }).collect();
            if names.iter().any(Option::is_some) {
                b["pin_names"] = serde_json::json!(names);
            }
        };
        attach(board);
        for other in board["other_boards"].as_array_mut().into_iter().flatten() {attach(other);}
    }
    Ok(parsed)
}

/// 单个 `.esch` / `.esch2` 文本解析：首行必须是 `{...}||...` 记录格式。
pub fn parse_jlc_single_text(text: &str) -> Result<JlcParsed, AppError> {
    let first = text.lines().map(|l| l.trim()).find(|l| !l.is_empty());
    match first {
        Some(line) if line.starts_with('{') && line.contains("||") => parse_jlc_streams(&[text]),
        _ => Err(AppError::bad_request(
            "INVALID_FILE",
            "不是有效的嘉立创工程记录流（首行应为 {json}||{json}| 格式）",
        )),
    }
}

/// 嘉立创属性中不进入“规格属性”的内部/字段键（小写比较）。
const JLC_IGNORE_KEYS: [&str; 30] = [
    "designator",
    "value",
    "footprint",
    "name",
    "symbol",
    "device",
    "unique id",
    "add into bom",
    "convert to pcb",
    "pcb layer",
    "reuse block",
    "group id",
    "channel id",
    "3d model",
    "3d model title",
    "3d model transform",
    "supplier",
    "supplier part",
    "supplier footprint",
    "manufacturer",
    "manufacturer part",
    "lcsc part name",
    "jlcpcb part class",
    "datasheet",
    "description",
    "footprints",
    "devices",
    "footprintname",
    "symbolname",
    "footprint verification",
];

fn normalize_key(key: &str) -> String {
    key.trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_jlc_ignored_key(key: &str) -> bool {
    let normalized = normalize_key(key);
    JLC_IGNORE_KEYS.contains(&normalized.as_str())
}

fn is_hex32_id(text: &str) -> bool {
    let t = text.trim();
    t.len() == 32 && t.bytes().all(|b| b.is_ascii_hexdigit())
}

fn strip_part_id_suffix(part_id: &str) -> String {
    let t = part_id.trim();
    match t.rsplit_once('.') {
        Some((head, _)) => head.to_string(),
        None => t.to_string(),
    }
}

fn merge_scalar(dst: &mut String, src: &str) {
    if dst.trim().is_empty() && !src.trim().is_empty() {
        *dst = src.to_string();
    }
}

struct WarningBudget {
    counts: HashMap<&'static str, usize>,
    limit: usize,
}

impl WarningBudget {
    fn new(limit: usize) -> Self {
        Self {
            counts: HashMap::new(),
            limit,
        }
    }

    fn push(
        &mut self,
        warnings: &mut Vec<ImportWarning>,
        row: Option<usize>,
        level: &str,
        code: &'static str,
        message: impl Into<String>,
    ) {
        let count = self.counts.entry(code).or_insert(0);
        if *count >= self.limit {
            return;
        }
        *count += 1;
        warnings.push(warning(row, level, code, message));
    }
}

fn build_jlc_rows(state: &RawParse) -> JlcParsed {
    let mut warnings: Vec<ImportWarning> = Vec::new();
    let mut budget = WarningBudget::new(WARNING_PER_CODE_LIMIT);

    if state.bad_lines > 0 {
        warnings.push(warning(
            None,
            "info",
            "PARSE_SKIPPED",
            format!("已忽略 {} 条无法解析的记录行", state.bad_lines),
        ));
    }

    let mut candidates: Vec<PreviewRow> = Vec::new();
    let mut missing_designator_count = 0usize;

    for page in &state.pages {
        for component in &page.components {
            let instance_attrs = page.attrs_by_parent.get(&component.id);
            let device_name = component
                .device_name_raw
                .as_deref()
                .and_then(parse_device_name);

            let device_uuid = instance_attrs
                .and_then(|attrs| attrs.get("Device"))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    device_name
                        .as_ref()
                        .map(|d| d.uuid.clone())
                        .filter(|s| !s.is_empty())
                });
            let device = device_uuid
                .as_deref()
                .and_then(|uuid| state.devices.get(uuid));

            let mut merged: BTreeMap<String, String> = BTreeMap::new();
            let mut tags: Vec<String> = Vec::new();
            if let Some(meta) = device {
                merged = meta.attributes.clone();
                tags = meta.tags.clone();
            }
            if let Some(attrs) = instance_attrs {
                for (key, value) in attrs {
                    let text = value.trim();
                    if !text.is_empty() {
                        merged.insert(key.clone(), text.to_string());
                    }
                }
            }

            let designator_raw = merged
                .get("Designator")
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            // 没有位号或仍是未编号占位（C? / R?）的器件不进入 BOM。
            if designator_raw.is_empty() || designator_raw.contains('?') {
                missing_designator_count += 1;
                continue;
            }
            let designators = designator::normalize_designators(&designator_raw);
            let designator_list = designator::parse_designators(&designators);
            if designator_list.is_empty() {
                continue;
            }
            let qty = designator_list.len() as i64;

            // DNP：Add into BOM 合并后为 no（忽略大小写）→ 跳过并提示。
            if merged
                .get("Add into BOM")
                .map(|s| s.trim().eq_ignore_ascii_case("no"))
                .unwrap_or(false)
            {
                budget.push(
                    &mut warnings,
                    None,
                    "info",
                    "DNP_SKIPPED",
                    format!("位号 {} 标记为不参与 BOM（Add into BOM=no），已跳过", designators),
                );
                continue;
            }

            let merged_get = |key: &str| -> String {
                merged
                    .get(key)
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default()
            };

            // value ← Value，空则 DeviceName.name，再空则 partId 去掉 ".xxx" 后缀。
            let mut value = merged_get("Value");
            if value.is_empty() {
                if let Some(dn) = &device_name {
                    value = dn.name.trim().to_string();
                }
            }
            if value.is_empty() {
                value = strip_part_id_suffix(&component.part_id);
            }

            // package ← Supplier Footprint，空则 Footprint（排除 32 位十六进制 id）。
            let mut package = merged_get("Supplier Footprint");
            if package.is_empty() {
                let footprint = merged_get("Footprint");
                if !footprint.is_empty() && !is_hex32_id(&footprint) {
                    package = footprint;
                }
            }

            let mpn = merged_get("Manufacturer Part");
            let manufacturer = merged_get("Manufacturer");
            let supplier = merged_get("Supplier");
            let supplier_part = crate::domain::dedupe::normalize_supplier_part(&merged_get("Supplier Part"));
            let mut description = merged_get("Description");
            if description.is_empty() {
                description = merged_get("LCSC Part Name");
            }
            let datasheet_url = merged_get("Datasheet");

            let category_name = category::infer_category(
                None,
                &tags,
                &designators,
                &format!("{value} {description}"),
            );

            // 规格属性：合并结果中除内部/字段键以外的键。
            let mut attributes: BTreeMap<String, String> = BTreeMap::new();
            let mut seen_keys: HashSet<String> = HashSet::new();
            for (key, raw_value) in &merged {
                if is_jlc_ignored_key(key) {
                    continue;
                }
                let text = raw_value.trim();
                if is_blank_attr_value(text) {
                    continue;
                }
                let spec = attr::attr_spec(key);
                if !seen_keys.insert(spec.key.clone()) {
                    continue;
                }
                let display = if spec.label.is_empty() {
                    key.trim().to_string()
                } else {
                    spec.label.clone()
                };
                attributes.insert(display, text.to_string());
            }
            supplement_extracted_attributes(
                &mut attributes,
                &mut seen_keys,
                &value,
                &description,
                true,
            );

            if supplier_part.is_empty() {
                budget.push(
                    &mut warnings,
                    None,
                    "warn",
                    "MISSING_SUPPLIER_PART",
                    format!("位号 {} 缺少立创料号（Supplier Part）", designators),
                );
            }

            let mut row = PreviewRow::empty(0);
            row.source_ref = Some(format!("{}:{}", page.uuid, component.id));
            row.designators = designators;
            row.qty = qty;
            row.value = value;
            row.package = package;
            row.mpn = mpn;
            row.manufacturer = manufacturer;
            row.supplier = supplier;
            row.supplier_part = supplier_part;
            row.description = description;
            row.datasheet_url = datasheet_url;
            row.category = category_name.to_string();
            row.attributes = attributes;
            candidates.push(row);
        }
    }
    if missing_designator_count > 0 {
        warnings.push(warning(
            None,
            "info",
            "MISSING_DESIGNATOR",
            format!("已跳过 {missing_designator_count} 个没有位号的器件（如图框/电源符号）"),
        ));
    }

    // 按候选身份分组合并（supplier_part 优先，其次 mpn+package，其次 value+package+manufacturer）。
    let row_count = candidates.len();
    let mut order: Vec<String> = Vec::new();
    let mut grouped: HashMap<String, PreviewRow> = HashMap::new();
    for row in candidates {
        let key = crate::import::table::candidate_identity(&row);
        if let Some(existing) = grouped.get_mut(&key) {
            merge_group_row(existing, row);
        } else {
            order.push(key.clone());
            grouped.insert(key, row);
        }
    }
    let mut items: Vec<PreviewRow> = Vec::with_capacity(order.len());
    for (index, key) in order.iter().enumerate() {
        let mut row = match grouped.remove(key) {
            Some(r) => r,
            None => continue,
        };
        row.row = index + 1;
        items.push(row);
    }

    // 统计：row_count=合并前器件数，groups=分组后行数，designator_count=唯一位号数，total_qty=qty 总和。
    let mut designator_union: HashSet<String> = HashSet::new();
    let mut total_qty: i64 = 0;
    for item in &items {
        total_qty += item.qty;
        for d in designator::parse_designators(&item.designators) {
            designator_union.insert(d);
        }
    }
    let stats = PreviewStats {
        row_count,
        groups: items.len(),
        designator_count: designator_union.len(),
        total_qty,
    };

    JlcParsed {
        items,
        warnings,
        stats,
        assets: Vec::new(),
        board_model: None,
    }
}

pub(crate) fn merge_group_row(dst: &mut PreviewRow, src: PreviewRow) {
    dst.designators = crate::import::table::merge_designators(&dst.designators, &src.designators);
    dst.qty = designator::count_designators(&dst.designators) as i64;
    for (key, value) in src.attributes {
        if value.trim().is_empty() {
            continue;
        }
        dst.attributes.entry(key).or_insert(value);
    }
    merge_scalar(&mut dst.value, &src.value);
    merge_scalar(&mut dst.package, &src.package);
    merge_scalar(&mut dst.mpn, &src.mpn);
    merge_scalar(&mut dst.manufacturer, &src.manufacturer);
    merge_scalar(&mut dst.supplier, &src.supplier);
    merge_scalar(&mut dst.supplier_part, &src.supplier_part);
    merge_scalar(&mut dst.assembly, &src.assembly);
    merge_scalar(&mut dst.confirm_status, &src.confirm_status);
    merge_scalar(&mut dst.note, &src.note);
    merge_scalar(&mut dst.description, &src.description);
    merge_scalar(&mut dst.datasheet_url, &src.datasheet_url);
    merge_scalar(&mut dst.category, &src.category);
}

// ---------------------------------------------------------------------------
// 工程名与 ZIP 容器
// ---------------------------------------------------------------------------

/// 去掉已知文件扩展名并 trim、截断到 100 字符（用于 suggested_project_name）。
pub fn clean_project_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = strip_known_extension(trimmed);
    truncate_chars(stripped.trim(), 100)
}

fn strip_known_extension(name: &str) -> &str {
    let lower = name.to_lowercase();
    for ext in [
        ".epro2", ".epro", ".eprj3", ".eprj2", ".eprj", ".esch2", ".esch", ".csv", ".xlsx",
        ".xls", ".xlsb", ".ods", ".kicad_pcb", ".kicad_sch", ".kicad_pro", ".schdoc",
        ".pcbdoc", ".prjpcb", ".sch", ".brd", ".kicad_sch.zip", ".zip",
    ] {
        if lower.ends_with(ext) {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

/// 按字符数截断（保留 UTF-8 边界）。
pub fn truncate_chars(input: &str, max_chars: usize) -> String {
    input.chars().take(max_chars).collect()
}

pub(super) fn read_zip_entry<R: IoRead + Seek>(
    archive: &mut zip::ZipArchive<R>,
    index: usize,
    budget: &mut u64,
) -> Result<Vec<u8>, AppError> {
    let file = archive
        .by_index(index)
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("读取压缩包条目失败：{e}")))?;
    let remaining = MAX_ZIP_UNCOMPRESSED_BYTES.saturating_sub(*budget);
    let mut limited = file.take(remaining.saturating_add(1));
    let mut out = Vec::new();
    limited
        .read_to_end(&mut out)
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("解压压缩包条目失败：{e}")))?;
    if out.len() as u64 > remaining {
        return Err(AppError::bad_request(
            "FILE_TOO_LARGE",
            "压缩包解压后体积超过上限（200MB）",
        ));
    }
    *budget += out.len() as u64;
    Ok(out)
}

// ---------------------------------------------------------------------------
// 工程图片资产：文档标题收集、MIME / 类型映射、尺寸解析
// ---------------------------------------------------------------------------

/// 从记录流中收集 `DOCHEAD` + `META.title`：uuid -> (docType, title)。
fn collect_doc_titles(stream: &str, out: &mut HashMap<String, (String, String)>) {
    let mut current: Option<String> = None;
    for raw_line in stream.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((head_str, body_str)) = line.split_once("||") else {
            continue;
        };
        let Ok(head) = serde_json::from_str::<Value>(head_str.trim()) else {
            continue;
        };
        let record_type = head.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if record_type != "DOCHEAD" && record_type != "META" {
            continue;
        }
        let body_text = body_str.trim().trim_end_matches('|').trim();
        if body_text.is_empty() {
            continue;
        }
        let Ok(body) = serde_json::from_str::<Value>(body_text) else {
            continue;
        };
        if record_type == "DOCHEAD" {
            let doc_type = body.get("docType").and_then(|v| v.as_str()).unwrap_or("");
            let uuid = body
                .get("uuid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            if !uuid.is_empty() && !doc_type.is_empty() {
                out.entry(uuid.clone())
                    .or_insert_with(|| (doc_type.to_string(), String::new()));
                current = Some(uuid);
            } else {
                current = None;
            }
        } else if let Some(uuid) = &current {
            if let Some(title) = body.get("title").and_then(|v| v.as_str()) {
                let title = title.trim();
                if !title.is_empty() {
                    if let Some(entry) = out.get_mut(uuid) {
                        if entry.1.is_empty() {
                            entry.1 = title.to_string();
                        }
                    }
                }
            }
        }
    }
}

/// 由图片扩展名判断 MIME；不支持的类型返回 None。
fn image_mime_from_name(name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    if lower.ends_with(".webp") {
        Some("image/webp".to_string())
    } else if lower.ends_with(".png") {
        Some("image/png".to_string())
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        Some("image/jpeg".to_string())
    } else {
        None
    }
}

/// 文档类型 → 资产类型：schematic | pcb | panel | other。
fn asset_kind_for_doc_type(doc_type: &str) -> String {
    match doc_type.to_ascii_uppercase().as_str() {
        "SCH_PAGE" | "SCH" | "SCH_PAGE2" => "schematic".to_string(),
        "PCB" => "pcb".to_string(),
        "PANEL" => "panel".to_string(),
        _ => "other".to_string(),
    }
}

/// 没有标题时的默认名称。
fn default_asset_name(kind: &str, doc_uuid: &str) -> String {
    let prefix = match kind {
        "schematic" => "原理图",
        "pcb" => "PCB",
        "panel" => "面板",
        _ => "图片",
    };
    let short: String = doc_uuid.chars().take(8).collect();
    if short.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix} {short}")
    }
}

/// 读取图片宽高（WebP / PNG / JPEG），只解析文件头，不依赖第三方库。
pub(crate) fn image_dimensions(data: &[u8], mime: &str) -> (Option<i64>, Option<i64>) {
    match mime {
        "image/png" => png_dimensions(data),
        "image/jpeg" => jpeg_dimensions(data),
        "image/webp" => webp_dimensions(data),
        _ => (None, None),
    }
}

fn png_dimensions(data: &[u8]) -> (Option<i64>, Option<i64>) {
    // PNG: 8 字节签名 + IHDR 块（长度 4 + "IHDR" 4 + 宽 4 + 高 4）
    if data.len() < 24 || &data[..8] != b"\x89PNG\r\n\x1a\n" {
        return (None, None);
    }
    let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]) as i64;
    let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]) as i64;
    (Some(width), Some(height))
}

fn jpeg_dimensions(data: &[u8]) -> (Option<i64>, Option<i64>) {
    // JPEG: 逐段扫描 SOF0/SOF1/SOF2 等（0xFFC0..=0xFFCF，排除 C4/C8/CC）。
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return (None, None);
    }
    let mut i = 2usize;
    while i + 9 < data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = data[i + 1];
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            i += 2;
            continue;
        }
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if i + 3 >= data.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
        if seg_len < 2 {
            break;
        }
        let is_sof = (0xC0..=0xCF).contains(&marker)
            && marker != 0xC4
            && marker != 0xC8
            && marker != 0xCC;
        if is_sof {
            if i + 8 < data.len() {
                let height = u16::from_be_bytes([data[i + 5], data[i + 6]]) as i64;
                let width = u16::from_be_bytes([data[i + 7], data[i + 8]]) as i64;
                return (Some(width), Some(height));
            }
            break;
        }
        i += 2 + seg_len;
    }
    (None, None)
}

fn webp_dimensions(data: &[u8]) -> (Option<i64>, Option<i64>) {
    // WebP: RIFF <size> WEBP，然后 VP8 / VP8L / VP8X 块。
    if data.len() < 30 || &data[..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return (None, None);
    }
    let chunk = &data[12..16];
    match chunk {
        b"VP8X" => {
            // VP8X: 4 字节 chunk 头 + 4 字节标志 + 3 字节宽-1 + 3 字节高-1（小端 24 位）
            if data.len() < 30 {
                return (None, None);
            }
            let w = (data[24] as i64) | ((data[25] as i64) << 8) | ((data[26] as i64) << 16);
            let h = (data[27] as i64) | ((data[28] as i64) << 8) | ((data[29] as i64) << 16);
            (Some(w + 1), Some(h + 1))
        }
        b"VP8 " => {
            // VP8 关键帧：chunk 头 8 字节 + 帧标签 3 字节 + 起始码 3 字节(9D 01 2A) + 宽 2 + 高 2（小端 14 位）
            if data.len() < 30 {
                return (None, None);
            }
            let w = u16::from_le_bytes([data[26], data[27]]) as i64 & 0x3FFF;
            let h = u16::from_le_bytes([data[28], data[29]]) as i64 & 0x3FFF;
            (Some(w), Some(h))
        }
        b"VP8L" => {
            // VP8L: chunk 头 8 字节 + 签名 0x2F + 14 位宽-1 + 14 位高-1
            if data.len() < 25 || data[20] != 0x2F {
                return (None, None);
            }
            let bits = u32::from_le_bytes([data[21], data[22], data[23], data[24]]);
            let w = (bits & 0x3FFF) as i64 + 1;
            let h = ((bits >> 14) & 0x3FFF) as i64 + 1;
            (Some(w), Some(h))
        }
        _ => (None, None),
    }
}

/// 解析 ZIP 容器：嘉立创 `.epro2` / `.epro` / `.eprj3` 或内嵌工作簿。
///
/// - 不解压到磁盘，逐条读取；条目数 <=500、总解压字节 <=200MB；
/// - 先收集所有 `*.epru` / `*.esch` / `*.esch2` 记录流（以及可选的 `project2.json`），
///   再统一解析（DEVICE 元数据可跨文件生效）；
/// - 若不含记录流但含 `xl/workbook.xml`，按表格（xlsx）解析原始字节。
pub fn parse_zip(
    bytes: &[u8],
    ext_format: &str,
    fallback_name: &str,
) -> Result<ZipOutcome, AppError> {
    let mut archive = zip::ZipArchive::new(IoCursor::new(bytes))
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("压缩包解析失败：{e}")))?;
    let len = archive.len();
    if len > MAX_ZIP_ENTRIES {
        return Err(AppError::bad_request(
            "INVALID_FILE",
            format!("压缩包条目数超过上限（{MAX_ZIP_ENTRIES} 个）"),
        ));
    }

    let mut entries: Vec<(usize, String)> = Vec::new();
    let mut declared_total: u64 = 0;
    for index in 0..len {
        let entry = archive
            .by_index_raw(index)
            .map_err(|e| AppError::bad_request("INVALID_FILE", format!("读取压缩包条目失败：{e}")))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        declared_total = declared_total.saturating_add(entry.size());
        if declared_total > MAX_ZIP_UNCOMPRESSED_BYTES {
            return Err(AppError::bad_request(
                "FILE_TOO_LARGE",
                "压缩包解压后体积超过上限（200MB）",
            ));
        }
        entries.push((index, name));
    }

    let has_workbook = entries
        .iter()
        .any(|(_, name)| name.eq_ignore_ascii_case("xl/workbook.xml"));
    let stream_entries: Vec<(usize, String)> = entries
        .iter()
        .filter(|(_, name)| {
            let lower = name.to_lowercase();
            lower.ends_with(".epru") || lower.ends_with(".esch") || lower.ends_with(".esch2")
        })
        .cloned()
        .collect();

    if stream_entries.is_empty() {
        if has_workbook {
            return Ok(ZipOutcome::Table(parse_workbook_bytes(bytes)?));
        }
        return Err(AppError::bad_request(
            "INVALID_FILE",
            "压缩包中未找到可识别的 BOM/工程内容（.epru/.esch/.esch2 或 xlsx）",
        ));
    }

    let mut budget = 0u64;
    let project_entry = entries.iter().find(|(_, name)| {
        let lower = name.to_lowercase();
        lower == "project2.json" || lower.ends_with("/project2.json")
    });
    let mut title: Option<String> = None;
    if let Some((index, _)) = project_entry {
        let data = read_zip_entry(&mut archive, *index, &mut budget)?;
        if let Ok(value) = serde_json::from_slice::<Value>(&data) {
            if let Some(t) = value.get("title").and_then(|v| v.as_str()) {
                let cleaned = clean_project_name(t);
                if !cleaned.is_empty() {
                    title = Some(cleaned);
                }
            }
        }
    }

    let mut texts: Vec<String> = Vec::with_capacity(stream_entries.len());
    let mut has_epru = false;
    for (index, name) in &stream_entries {
        if name.to_lowercase().ends_with(".epru") {
            has_epru = true;
        }
        let data = read_zip_entry(&mut archive, *index, &mut budget)?;
        texts.push(decode_text(&data));
    }
    let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
    let mut parsed = parse_documents(&refs)?;

    // 图片资产：IMAGE/<docUuid>.webp（嘉立创专业版保存工程时生成），映射为原理图/PCB 预览。
    // 文档标题来自记录流中的 DOCHEAD + META.title；缺失时按 docType 回退命名。
    let image_entries: Vec<(usize, String)> = entries
        .iter()
        .filter(|(_, name)| {
            let lower = name.to_lowercase();
            (lower.starts_with("image/") || lower.contains("/image/")) && !lower.ends_with('/')
        })
        .cloned()
        .collect();
    if !image_entries.is_empty() {
        let mut doc_titles: HashMap<String, (String, String)> = HashMap::new();
        for text in &texts {
            collect_doc_titles(text, &mut doc_titles);
        }
        let mut assets: Vec<ExtractedAsset> = Vec::new();
        let mut total_bytes: usize = 0;
        for (index, name) in &image_entries {
            if assets.len() >= MAX_ASSET_COUNT {
                break;
            }
            let Some(mime) = image_mime_from_name(name) else {
                continue;
            };
            let file_name = name.rsplit('/').next().unwrap_or(name);
            let stem = file_name
                .rsplit_once('.')
                .map(|(s, _)| s)
                .unwrap_or(file_name);
            let doc_uuid = stem.to_lowercase();
            let data = match read_zip_entry(&mut archive, *index, &mut budget) {
                Ok(d) => d,
                Err(_) => continue,
            };
            if data.is_empty() || data.len() > MAX_ASSET_BYTES {
                continue;
            }
            if total_bytes + data.len() > MAX_ASSETS_TOTAL_BYTES {
                break;
            }
            total_bytes += data.len();
            let (kind, name_label) = match doc_titles.get(&doc_uuid) {
                Some((doc_type, title)) => {
                    let kind = asset_kind_for_doc_type(doc_type);
                    let label = if title.trim().is_empty() {
                        default_asset_name(&kind, &doc_uuid)
                    } else {
                        title.trim().to_string()
                    };
                    (kind, label)
                }
                None => ("other".to_string(), default_asset_name("other", &doc_uuid)),
            };
            let (width, height) = image_dimensions(&data, &mime);
            assets.push(ExtractedAsset {
                key: file_name.to_string(),
                kind,
                name: name_label,
                doc_uuid,
                mime,
                width,
                height,
                data,
            });
        }
        for sheet in parsed.assets {
            if assets.len() < MAX_ASSET_COUNT && total_bytes + sheet.data.len() <= MAX_ASSETS_TOTAL_BYTES &&
                !assets.iter().any(|a| a.doc_uuid == sheet.doc_uuid || a.key == sheet.key) {
                total_bytes += sheet.data.len();
                assets.push(sheet);
            }
        }
        parsed.assets = assets;
    }

    complete_pcb_assets(&mut parsed);
    let detected_format = if !ext_format.is_empty() {
        ext_format.to_string()
    } else if has_epru {
        "jlc_epro2".to_string()
    } else {
        "jlc_epro".to_string()
    };
    let suggested_project_name = title.unwrap_or_else(|| fallback_name.to_string());

    Ok(ZipOutcome::Jlc {
        parsed,
        detected_format,
        suggested_project_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_project_name_strips_extension() {
        assert_eq!(clean_project_name("  MyBoard.epro2 "), "MyBoard");
        assert_eq!(clean_project_name("BOM.csv"), "BOM");
        assert_eq!(clean_project_name("NoExt"), "NoExt");
    }

    #[test]
    fn part_id_suffix_stripped() {
        assert_eq!(strip_part_id_suffix("HGC0805R5106K500NSLJ.1"), "HGC0805R5106K500NSLJ");
        assert_eq!(strip_part_id_suffix("abcdef"), "abcdef");
    }

    #[test]
    fn hex_id_detection() {
        assert!(is_hex32_id("855ff88d92c42c1b1a2b3c4d5e6f7a8b"));
        assert!(!is_hex32_id("C0805"));
        assert!(!is_hex32_id("855ff88d92c42c1b1a2b3c4d5e6f7a8"));
    }

    #[test]
    fn ignore_keys_case_insensitive() {
        assert!(is_jlc_ignored_key("Add into BOM"));
        assert!(is_jlc_ignored_key("3D Model Title"));
        assert!(is_jlc_ignored_key("Supplier Footprint"));
        assert!(!is_jlc_ignored_key("Voltage Rating"));
        assert!(!is_jlc_ignored_key("Operating Temperature Range"));
    }

}
