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
    /// 工程状态：active
    pub project_status: String,
    /// 该工程是否已装配扣减库存
    pub consumed: bool,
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
    /// 现有库存（手头实物数量）
    pub stock_qty: i64,
    /// 已占用：所有 active 且未扣减工程的本物料 BOM 用量合计
    pub reserved_qty: i64,
    /// 可用量 = 现有库存 - 已占用（可为负）
    pub available_qty: i64,
    /// 是否已加入物料库（false = 由工程导入生成、尚未入库，不在物料库列表中显示）
    #[serde(default)]
    pub in_library: bool,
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
    /// 现有库存（绝对值，>= 0）；PATCH 时写入差额流水
    pub stock_qty: Option<i64>,
    /// key → 新值；值为 null 或空字符串表示删除该属性；未出现的 key 保持不变。
    pub attributes: Option<BTreeMap<String, Option<String>>>,
}

/// 库存调整请求：`qty`（设为绝对值）与 `delta`（增减量）二选一。
#[derive(Debug, Clone, Deserialize, Default)]
pub struct StockUpdateRequest {
    pub qty: Option<i64>,
    pub delta: Option<i64>,
    pub note: Option<String>,
}

/// 一条库存流水。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockMovement {
    pub id: i64,
    pub batch_id: String,
    pub part_id: i64,
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    pub delta: i64,
    /// set | adjust | consume | unconsume
    pub kind: String,
    pub note: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockMovementsResponse {
    pub items: Vec<StockMovement>,
}

/// 装配扣减请求。
#[derive(Debug, Clone, Deserialize, Default)]
pub struct ConsumeRequest {
    /// 库存不足时是否仍强制扣减（允许扣成负数）
    pub allow_negative: Option<bool>,
    pub note: Option<String>,
}

/// 某颗物料在扣减时的缺口。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockShortage {
    pub part_id: i64,
    pub value: String,
    pub package: String,
    pub required: i64,
    pub stock_qty: i64,
    pub shortage: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsumeResponse {
    pub project_id: i64,
    pub batch_id: String,
    pub consumed_at: String,
    pub lines: i64,
    pub total_qty: i64,
    pub allow_negative: bool,
    /// 允许负库存时实际产生的缺口（正常情况下为空）
    pub shortages: Vec<StockShortage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnconsumeResponse {
    pub project_id: i64,
    /// 被恢复的 consume 批次
    pub restored_batch_id: Option<String>,
    /// 本次恢复流水使用的批次
    pub new_batch_id: String,
    pub restored_lines: i64,
    pub restored_qty: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartSaveResponse {
    pub part: Part,
    pub reused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartListResponse {
    #[serde(default)]
    pub projects_by_part: std::collections::BTreeMap<i64, Vec<ProjectRef>>,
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
    /// active
    pub status: String,
    /// 是否已装配扣减库存
    pub stock_consumed: bool,
    /// 最近一次装配扣减时间
    pub consumed_at: Option<String>,
    pub line_count: i64,
    pub part_count: i64,
    pub total_qty: i64,
    pub category_count: i64,
    /// 工程图片资产数量
    pub asset_count: i64,
    /// 缺料行数（已扣减工程为 0；active 看全局可用量是否为负）
    pub shortage_count: i64,
    /// 本工程 BOM 中尚未加入物料库的物料数
    #[serde(default)]
    pub pending_part_count: i64,
    /// 是否存在可查看的 PCB 3D 模型
    #[serde(default)]
    pub has_board_model: bool,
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
    /// 本行是否缺料（与工程 shortage_count 口径一致）
    #[serde(default)]
    pub is_shortage: bool,
    /// 缺料数量（不缺料时为 0）
    #[serde(default)]
    pub shortage_qty: i64,
    pub part: Part,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDetail {
    pub project: ProjectSummary,
    pub items: Vec<BomItem>,
    /// 工程图片资产元数据（不含图片字节）
    pub assets: Vec<ProjectAssetMeta>,
}

/// 工程图片资产元数据（GET /api/projects/{id} 返回；图片字节走 /api/projects/{id}/assets/{asset_id}）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectAssetMeta {
    pub id: i64,
    pub project_id: i64,
    /// schematic | pcb | panel | other
    pub kind: String,
    pub name: String,
    pub doc_uuid: String,
    pub mime: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub byte_size: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProjectCreate {
    pub name: String,
    pub description: Option<String>,
    /// active，缺省 active
    pub status: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProjectPatch {
    pub name: Option<String>,
    pub description: Option<String>,
    /// active（兼容字段）
    pub status: Option<String>,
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
    /// 全部物料现有库存合计
    pub total_stock: i64,
    /// 可用量 <= 0 的物料数（含缺货与被占满）
    pub low_stock_parts: i64,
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
    /// 工程图片资产（嘉立创工程包内 IMAGE/<docUuid>.webp 等），CSV/Excel 为空
    pub assets: Vec<PreviewAsset>,
    /// 是否解析出可查看的 PCB 3D 模型
    #[serde(default)]
    pub has_board_model: bool,
}

/// 添加到物料库请求：每个物料一项，qty 为本次入库的现有库存数量。
#[derive(Debug, Clone, Deserialize)]
pub struct AddToLibraryRequest {
    #[serde(default)]
    pub restock: bool,
    pub items: Vec<AddToLibraryItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddToLibraryItem {
    pub part_id: i64,
    pub qty: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddToLibraryResponse {
    pub added: i64,
    pub skipped: i64,
    pub parts: Vec<Part>,
}

/// 暂存阶段的工程图片资产（用于导入向导预览；字节走 /api/import/preview-asset/{token}/{key}）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewAsset {
    pub key: String,
    /// schematic | pcb | panel | other
    pub kind: String,
    pub name: String,
    pub doc_uuid: String,
    pub mime: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub byte_size: i64,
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
    #[serde(flatten)]
    pub preview: PreviewJsonRequest,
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
    /// 本次写入的工程图片资产数量
    pub assets_saved: i64,
    pub warnings: Vec<ImportWarning>,
}

// ---------------------------------------------------------------------------
// 设置与 MCP
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsResponse {
    pub site_name: String,
    pub mcp_enabled: bool,
    /// 当前 MCP 访问令牌；空字符串表示尚未生成
    pub mcp_token: String,
    pub version: String,
    /// MCP 端点路径（相对站点根路径），固定为 `/mcp`
    pub mcp_endpoint: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SettingsPatch {
    pub site_name: Option<String>,
    pub mcp_enabled: Option<bool>,
}

/// MCP 工具元信息（供设置页展示；与 MCP `tools/list` 的 name/description/inputSchema 一致）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub input_schema: serde_json::Value,
    #[serde(rename = "readOnly")]
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpInfoResponse {
    pub enabled: bool,
    pub endpoint_path: String,
    pub protocol_version: String,
    pub server_name: String,
    pub server_version: String,
    pub tools: Vec<McpToolInfo>,
}
