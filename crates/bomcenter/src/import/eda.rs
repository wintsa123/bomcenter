//! EDA 原生工程解析（KiCad / Eagle / Altium 等）共用的小工具。
//!
//! 各解析器把器件实例转成 `PreviewRow` 候选行，再交给 [`finalize`] 按
//! `candidate_identity` 合并位号、补齐数量并生成 `PreviewStats`。

use crate::api_types::{ImportWarning, PreviewRow, PreviewStats};
use crate::domain::{category, designator};
use crate::import::jlc::merge_group_row;
use crate::import::table::{candidate_identity, is_blank_attr_value};
use std::collections::{HashMap, HashSet};

/// 原生 EDA 工程解析结果。
#[derive(Debug, Clone, Default)]
pub struct EdaParsed {
    pub items: Vec<PreviewRow>,
    pub warnings: Vec<ImportWarning>,
    pub stats: PreviewStats,
    /// PCB 3D 模型（JSON 值，结构同 `import::board3d::BoardModel`）；没有 PCB 数据时为 None。
    pub board_model: Option<serde_json::Value>,
}

/// 合并候选行：按 `candidate_identity` 分组，合并位号并重算 qty，重新编号 row。
///
/// 合并前 `row_count` 记录器件实例数，`groups` 为合并后的行数。
pub fn finalize(candidates: Vec<PreviewRow>, warnings: Vec<ImportWarning>) -> EdaParsed {
    let row_count = candidates.len();
    let mut order: Vec<String> = Vec::new();
    let mut grouped: HashMap<String, PreviewRow> = HashMap::new();
    for row in candidates {
        let key = candidate_identity(&row);
        if let Some(existing) = grouped.get_mut(&key) {
            merge_group_row(existing, row);
        } else {
            order.push(key.clone());
            grouped.insert(key, row);
        }
    }
    let mut items: Vec<PreviewRow> = Vec::with_capacity(order.len());
    for (index, key) in order.iter().enumerate() {
        let Some(mut row) = grouped.remove(key) else {
            continue;
        };
        row.row = index + 1;
        items.push(row);
    }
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
    EdaParsed {
        items,
        warnings,
        stats,
        board_model: None,
    }
}

/// 封装名去掉库前缀（`Resistor_SMD:R_0603` → `R_0603`）。
pub fn strip_lib_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    let name = trimmed.rsplit(':').next().unwrap_or(trimmed);
    name.trim().to_string()
}

/// 位号前缀 → 默认分类（已知前缀直接判定，避免按 value 推断出错）。
fn category_from_designator(designators: &str) -> Option<&'static str> {
    let first = designators
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches(|c: char| c.is_ascii_digit());
    let prefix = first.trim();
    if prefix.is_empty() {
        return None;
    }
    match prefix {
        "R" | "RN" | "RP" | "VR" => Some("电阻"),
        "C" => Some("电容"),
        "L" | "T" | "TR" => Some("电感/变压器"),
        "D" | "LED" | "ZD" => Some("二极管/LED"),
        "Q" | "U" if prefix == "Q" => Some("晶体管/MOS"),
        "J" | "P" | "CN" | "CON" | "H" | "X" => Some("连接器"),
        "SW" | "S" | "K" | "KEY" | "BTN" => Some("开关/按键"),
        "Y" | "X1" | "XTAL" | "OSC" => Some("晶振/振荡器"),
        "U" | "IC" | "M" | "MOD" => Some("集成电路/模块"),
        "F" | "FU" | "TVS" | "ESD" | "MOV" => Some("保护器件"),
        "ANT" | "A" => Some("射频/天线"),
        "TP" | "MH" | "LS" | "BZ" | "M1" => Some("机电/其他"),
        _ => None,
    }
}

/// 为候选行推断分类（显式分类优先；否则按位号前缀、再按 value/description 推断）。
pub fn infer_category(
    designators: &str,
    value: &str,
    description: &str,
    explicit: &str,
) -> String {
    let explicit = explicit.trim();
    if !explicit.is_empty() {
        return explicit.to_string();
    }
    if let Some(name) = category_from_designator(designators) {
        return name.to_string();
    }
    let guessed = category::infer_category(
        None,
        &[],
        designators,
        &format!("{value} {description}"),
    );
    if guessed.trim().is_empty() {
        category::DEFAULT_CATEGORY.to_string()
    } else {
        guessed.to_string()
    }
}

/// 已知核心字段（不进入规格属性）。
const CORE_KEYS: [&str; 20] = [
    "reference",
    "designator",
    "value",
    "footprint",
    "package",
    "description",
    "datasheet",
    "datasheet url",
    "mpn",
    "manufacturer",
    "manufacturer part number",
    "mfr part number",
    "supplier",
    "supplier part",
    "supplier part number",
    "lcsc",
    "lcsc part",
    "lcsc part number",
    "lcsc part #",
    "jlcpcb part #",
];

/// 从原生工程的自定义属性表中挑选规格属性（已知属性标签映射 + 补充抽取）。
///
/// `raw` 是原始 key→value（如 KiCad 的 property、Eagle 的 attribute、Altium 的参数），
/// 返回 `PreviewRow.attributes` 使用的“显示标签 → 值”映射。
pub fn extract_attributes(
    raw: &[(String, String)],
    value: &str,
    description: &str,
) -> std::collections::BTreeMap<String, String> {
    let mut attributes = std::collections::BTreeMap::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    for (key, raw_value) in raw {
        let key_trim = key.trim();
        let text = raw_value.trim();
        if key_trim.is_empty() || is_blank_attr_value(text) {
            continue;
        }
        let lower = key_trim.to_lowercase();
        if CORE_KEYS.contains(&lower.as_str()) {
            continue;
        }
        let spec = crate::domain::attr::attr_spec(key_trim);
        if spec.label.is_empty() {
            // 未识别的自定义字段：保留原 key（去重，最多 12 个，避免属性爆炸）
            if attributes.len() >= 12 {
                continue;
            }
            if seen_keys.insert(lower) {
                attributes.insert(key_trim.to_string(), text.to_string());
            }
            continue;
        }
        if !seen_keys.insert(spec.key.clone()) {
            continue;
        }
        attributes.insert(spec.label.clone(), text.to_string());
    }
    crate::import::table::supplement_extracted_attributes(
        &mut attributes,
        &mut seen_keys,
        value,
        description,
        true,
    );
    attributes
}

/// 把一条候选器件填充为 `PreviewRow`（自动设置 row=0，稍后 finalize 重排）。
#[allow(clippy::too_many_arguments)]
pub fn make_row(
    designators: &str,
    value: &str,
    package: &str,
    mpn: &str,
    manufacturer: &str,
    supplier: &str,
    supplier_part: &str,
    description: &str,
    datasheet_url: &str,
    note: &str,
    attributes: std::collections::BTreeMap<String, String>,
    source_ref: Option<String>,
) -> PreviewRow {
    let designators = designator::normalize_designators(designators);
    let qty = designator::count_designators(&designators).max(1) as i64;
    let category = infer_category(&designators, value, description, "");
    let mut row = PreviewRow::empty(0);
    row.source_ref = source_ref;
    row.designators = designators;
    row.qty = qty;
    row.value = value.trim().to_string();
    row.package = package.trim().to_string();
    row.mpn = mpn.trim().to_string();
    row.manufacturer = manufacturer.trim().to_string();
    row.supplier = supplier.trim().to_string();
    row.supplier_part = supplier_part.trim().to_string();
    row.description = description.trim().to_string();
    row.datasheet_url = datasheet_url.trim().to_string();
    row.note = note.trim().to_string();
    row.category = category;
    row.attributes = attributes;
    rate_value_fallback(&mut row);
    row
}

/// value 兜底：value → mpn → supplier_part → package → “未命名物料”。
pub fn rate_value_fallback(row: &mut PreviewRow) {
    if !row.value.trim().is_empty() {
        return;
    }
    if !row.mpn.trim().is_empty() {
        row.value = row.mpn.trim().to_string();
    } else if !row.supplier_part.trim().is_empty() {
        row.value = row.supplier_part.trim().to_string();
    } else if !row.package.trim().is_empty() {
        row.value = row.package.trim().to_string();
    } else {
        row.value = "未命名物料".to_string();
    }
}
