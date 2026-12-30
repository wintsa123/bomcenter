//! HTTP API 的公开数据结构（与 web/src/api/types.ts、docs/API.md 保持一致）。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub error: ApiError,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttributeValue {
    pub attribute_id: i64,
    pub key: String,
    pub label: String,
    pub unit: String,
    pub data_type: String,
    pub value_text: String,
    pub value_num: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Usage {
    pub project_id: i64,
    pub project_name: String,
    pub qty: i64,
    pub designators: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Part {
    pub id: i64,
    pub category_id: i64,
    pub category_name: String,
    pub value: String,
    pub package: String,
    pub mpn: String,
    pub manufacturer: String,
    pub supplier: String,
    pub supplier_part: String,
    pub description: String,
    pub datasheet_url: String,
    pub attributes: Vec<AttributeValue>,
    pub usage: Vec<Usage>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PartInput {
    pub category_id: Option<i64>,
    pub value: Option<String>,
    pub package: Option<String>,
    pub mpn: Option<String>,
    pub manufacturer: Option<String>,
    pub supplier: Option<String>,
    pub supplier_part: Option<String>,
    pub description: Option<String>,
    pub datasheet_url: Option<String>,
    /// key → 新值；值为 null 或空字符串表示删除该属性；未出现的 key 保持不变。
    pub attributes: Option<BTreeMap<String, Option<String>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartSaveResponse {
    pub part: Part,
    pub reused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartListResponse {
    pub items: Vec<Part>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Category {
    pub id: i64,
    pub name: String,
    pub sort_order: i32,
    pub part_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CategoryCreate {
    pub name: String,
    pub sort_order: Option<i32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CategoryPatch {
    pub name: Option<String>,
    pub sort_order: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttributeDef {
    pub id: i64,
    pub key: String,
    pub label: String,
    pub data_type: String,
    pub unit: String,
    pub sort_order: i32,
    pub filterable: bool,
    pub part_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AttributeCreate {
    pub label: String,
    pub key: Option<String>,
    pub data_type: Option<String>,
    pub unit: Option<String>,
    pub sort_order: Option<i32>,
    pub filterable: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AttributePatch {
    pub label: Option<String>,
    pub data_type: Option<String>,
    pub unit: Option<String>,
    pub sort_order: Option<i32>,
    pub filterable: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub source_type: String,
    pub source_file: String,
    pub line_count: i64,
    pub part_count: i64,
    pub total_qty: i64,
    pub category_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BomItem {
    pub id: i64,
    pub project_id: i64,
    pub part_id: i64,
    pub designators: String,
    pub qty: i64,
    pub note: String,
    pub assembly: String,
    pub confirm_status: String,
    pub created_at: String,
    pub updated_at: String,
    pub part: Part,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDetail {
    pub project: ProjectSummary,
    pub items: Vec<BomItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProjectCreate {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProjectPatch {
    pub name: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BomItemCreate {
    pub part_id: Option<i64>,
    pub new_part: Option<PartInput>,
    pub designators: Option<String>,
    pub qty: Option<i64>,
    pub note: Option<String>,
    pub assembly: Option<String>,
    pub confirm_status: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BomItemPatch {
    pub designators: Option<String>,
    pub qty: Option<i64>,
    pub note: Option<String>,
    pub assembly: Option<String>,
    pub confirm_status: Option<String>,
    pub part_id: Option<i64>,
    pub new_part: Option<PartInput>,
    pub merge: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stats {
    pub parts: i64,
    pub projects: i64,
    pub bom_items: i64,
    pub used_parts: i64,
    pub unused_parts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValueCount {
    pub value: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRef {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FacetValue {
    pub value: String,
    pub value_num: Option<f64>,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttributeFacet {
    pub id: i64,
    pub key: String,
    pub label: String,
    pub unit: String,
    pub data_type: String,
    pub filterable: bool,
    pub sort_order: i32,
    pub values: Vec<FacetValue>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FacetsResponse {
    pub stats: Stats,
    pub categories: Vec<Category>,
    pub manufacturers: Vec<ValueCount>,
    pub packages: Vec<ValueCount>,
    pub projects: Vec<ProjectRef>,
    pub attributes: Vec<AttributeFacet>,
}

pub const IMPORT_FIELDS: [&str; 14] = [
    "designator",
    "qty",
    "value",
    "package",
    "mpn",
    "manufacturer",
    "supplier",
    "supplier_part",
    "assembly",
    "confirm_status",
    "note",
    "description",
    "datasheet_url",
    "category",
];

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct ColumnMapping {
    pub designator: Option<usize>,
    pub qty: Option<usize>,
    pub value: Option<usize>,
    pub package: Option<usize>,
    pub mpn: Option<usize>,
    pub manufacturer: Option<usize>,
    pub supplier: Option<usize>,
    pub supplier_part: Option<usize>,
    pub assembly: Option<usize>,
    pub confirm_status: Option<usize>,
    pub note: Option<usize>,
    pub description: Option<usize>,
    pub datasheet_url: Option<usize>,
    pub category: Option<usize>,
}

impl ColumnMapping {
    pub fn used_columns(&self) -> Vec<usize> {
        [
            self.designator,
            self.qty,
            self.value,
            self.package,
            self.mpn,
            self.manufacturer,
            self.supplier,
            self.supplier_part,
            self.assembly,
            self.confirm_status,
            self.note,
            self.description,
            self.datasheet_url,
            self.category,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewRow {
    pub row: usize,
    #[serde(default)]
    pub source_ref: Option<String>,
    pub designators: String,
    pub qty: i64,
    pub value: String,
    pub package: String,
    pub mpn: String,
    pub manufacturer: String,
    pub supplier: String,
    pub supplier_part: String,
    pub assembly: String,
    pub confirm_status: String,
    pub note: String,
    pub description: String,
    pub datasheet_url: String,
    pub category: String,
    pub attributes: BTreeMap<String, String>,
}

impl PreviewRow {
    pub fn empty(row: usize) -> Self {
        Self {
            row,
            source_ref: None,
            designators: String::new(),
            qty: 1,
            value: String::new(),
            package: String::new(),
            mpn: String::new(),
            manufacturer: String::new(),
            supplier: String::new(),
            supplier_part: String::new(),
            assembly: String::new(),
            confirm_status: String::new(),
            note: String::new(),
            description: String::new(),
            datasheet_url: String::new(),
            category: String::new(),
            attributes: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportWarning {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<usize>,
    pub level: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PreviewStats {
    pub row_count: usize,
    pub groups: usize,
    pub designator_count: usize,
    pub total_qty: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewResponse {
    pub token: String,
    pub kind: String,
    pub detected_format: String,
    pub original_name: String,
    pub sheets: Vec<String>,
    pub sheet: Option<String>,
    pub header_row: Option<usize>,
    pub headers: Vec<String>,
    pub mapping: Option<ColumnMapping>,
    pub attribute_columns: Vec<usize>,
    pub preview_rows: Vec<PreviewRow>,
    pub items: Option<Vec<PreviewRow>>,
    pub warnings: Vec<ImportWarning>,
    pub stats: PreviewStats,
    pub suggested_project_name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PreviewJsonRequest {
    pub token: String,
    pub sheet: Option<String>,
    pub header_row: Option<usize>,
    pub mapping: Option<ColumnMapping>,
    pub attribute_columns: Option<Vec<usize>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ImportMode {
    Create,
    Replace,
    Merge,
}

impl ImportMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ImportMode::Create => "create",
            ImportMode::Replace => "replace",
            ImportMode::Merge => "merge",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImportCommitRequest {
    pub token: String,
    pub sheet: Option<String>,
    pub header_row: Option<usize>,
    pub mapping: Option<ColumnMapping>,
    pub attribute_columns: Option<Vec<usize>>,
    pub project: ProjectSpec,
    pub mode: ImportMode,
    pub target_project_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportCommitResponse {
    pub project_id: i64,
    pub project_name: String,
    pub mode: ImportMode,
    pub parts_created: i64,
    pub parts_reused: i64,
    pub parts_updated: i64,
    pub lines_created: i64,
    pub lines_merged: i64,
    pub lines_removed: i64,
    pub designator_count: usize,
    pub total_qty: i64,
    pub warnings: Vec<ImportWarning>,
}
