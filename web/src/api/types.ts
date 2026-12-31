// 与 crates/bomcenter/src/api_types.rs 保持一致。

export interface ApiErrorPayload {
  code: string;
  message: string;
  details?: unknown;
}

export interface AttributeValue {
  attribute_id: number;
  key: string;
  label: string;
  unit: string;
  data_type: 'text' | 'number' | string;
  value_text: string;
  value_num: number | null;
}

export interface Usage {
  project_id: number;
  project_name: string;
  qty: number;
  designators: string;
  /** active */
  project_status: string;
  /** 该工程是否已装配扣减库存 */
  consumed: boolean;
}

export interface Part {
  id: number;
  category_id: number;
  category_name: string;
  value: string;
  package: string;
  mpn: string;
  manufacturer: string;
  supplier: string;
  supplier_part: string;
  description: string;
  datasheet_url: string;
  /** 现有库存（手头实物数量） */
  stock_qty: number;
  /** 已占用：所有 active 且未扣减工程的本物料 BOM 用量合计 */
  reserved_qty: number;
  /** 可用量 = 现有库存 - 已占用（可为负） */
  available_qty: number;
  /** 是否已加入物料库（false = 工程导入生成、尚未入库） */
  in_library: boolean;
  attributes: AttributeValue[];
  usage: Usage[];
  created_at: string;
  updated_at: string;
}

export interface PartInput {
  category_id?: number;
  value?: string;
  package?: string;
  mpn?: string;
  manufacturer?: string;
  supplier?: string;
  supplier_part?: string;
  description?: string;
  datasheet_url?: string;
  /** 现有库存（绝对值，>= 0） */
  stock_qty?: number;
  attributes?: Record<string, string | null>;
}

export interface StockUpdateRequest {
  qty?: number;
  delta?: number;
  note?: string;
}

export interface StockMovement {
  id: number;
  batch_id: string;
  part_id: number;
  project_id: number | null;
  project_name: string | null;
  delta: number;
  /** set | adjust | consume | unconsume */
  kind: 'set' | 'adjust' | 'consume' | 'unconsume' | string;
  note: string;
  created_at: string;
}

export interface StockMovementsResponse {
  items: StockMovement[];
}

export interface ConsumeRequest {
  allow_negative?: boolean;
  note?: string;
}

export interface StockShortage {
  part_id: number;
  value: string;
  package: string;
  required: number;
  stock_qty: number;
  shortage: number;
}

export interface ConsumeResponse {
  project_id: number;
  batch_id: string;
  consumed_at: string;
  lines: number;
  total_qty: number;
  allow_negative: boolean;
  shortages: StockShortage[];
}

export interface UnconsumeResponse {
  project_id: number;
  restored_batch_id: string | null;
  new_batch_id: string;
  restored_lines: number;
  restored_qty: number;
}

export interface PartSaveResponse {
  part: Part;
  reused: boolean;
}

export interface PartListResponse {
  projects_by_part: Record<number, ProjectRef[]>;
  items: Part[];
  total: number;
  page: number;
  page_size: number;
}

export interface Category {
  id: number;
  name: string;
  sort_order: number;
  part_count: number;
}

export interface AttributeDef {
  id: number;
  key: string;
  label: string;
  data_type: 'text' | 'number' | string;
  unit: string;
  sort_order: number;
  filterable: boolean;
  part_count: number;
}

export interface ProjectSummary {
  id: number;
  name: string;
  description: string;
  source_type: string;
  source_file: string;
  /** active */
  status: string;
  /** 是否已装配扣减库存 */
  stock_consumed: boolean;
  /** 最近一次装配扣减时间 */
  consumed_at: string | null;
  line_count: number;
  part_count: number;
  total_qty: number;
  category_count: number;
  /** 工程图片资产数量 */
  asset_count: number;
  /** 缺料行数 */
  shortage_count: number;
  /** 本工程 BOM 中尚未加入物料库的物料数 */
  pending_part_count: number;
  /** 是否存在可查看的 PCB 3D 模型 */
  has_board_model: boolean;
  created_at: string;
  updated_at: string;
}

export interface ProjectAssetMeta {
  id: number;
  project_id: number;
  /** schematic | pcb | panel | other */
  kind: 'schematic' | 'pcb' | 'panel' | 'other' | string;
  name: string;
  doc_uuid: string;
  mime: string;
  width: number | null;
  height: number | null;
  byte_size: number;
  created_at: string;
}

export interface BomItem {
  id: number;
  project_id: number;
  part_id: number;
  designators: string;
  qty: number;
  note: string;
  assembly: string;
  confirm_status: string;
  created_at: string;
  updated_at: string;
  /** 本行是否缺料 */
  is_shortage: boolean;
  /** 缺料数量（不缺料为 0） */
  shortage_qty: number;
  part: Part;
}

export interface ProjectDetail {
  project: ProjectSummary;
  items: BomItem[];
  assets: ProjectAssetMeta[];
}

export interface Stats {
  parts: number;
  projects: number;
  bom_items: number;
  used_parts: number;
  unused_parts: number;
  /** 全部物料现有库存合计 */
  total_stock: number;
  /** 可用量 <= 0 的物料数（含缺货与被占满） */
  low_stock_parts: number;
}

export interface ValueCount {
  value: string;
  count: number;
}

export interface ProjectRef {
  id: number;
  name: string;
}

export interface FacetValue {
  value: string;
  value_num: number | null;
  count: number;
}

export interface AttributeFacet {
  id: number;
  key: string;
  label: string;
  unit: string;
  data_type: 'text' | 'number' | string;
  filterable: boolean;
  sort_order: number;
  values: FacetValue[];
  min: number | null;
  max: number | null;
}

export interface FacetsResponse {
  stats: Stats;
  categories: Category[];
  manufacturers: ValueCount[];
  packages: ValueCount[];
  projects: ProjectRef[];
  attributes: AttributeFacet[];
}

export type ImportKind = 'table' | 'jlc_project';

export interface ColumnMapping {
  designator?: number | null;
  qty?: number | null;
  value?: number | null;
  package?: number | null;
  mpn?: number | null;
  manufacturer?: number | null;
  supplier?: number | null;
  supplier_part?: number | null;
  assembly?: number | null;
  confirm_status?: number | null;
  note?: number | null;
  description?: number | null;
  datasheet_url?: number | null;
  category?: number | null;
}

export type MappingKey = keyof ColumnMapping;

export interface PreviewRow {
  row: number;
  source_ref?: string | null;
  designators: string;
  qty: number;
  value: string;
  package: string;
  mpn: string;
  manufacturer: string;
  supplier: string;
  supplier_part: string;
  assembly: string;
  confirm_status: string;
  note: string;
  description: string;
  datasheet_url: string;
  category: string;
  attributes: Record<string, string>;
}

export interface ImportWarning {
  row?: number | null;
  level: string;
  code: string;
  message: string;
}

export interface PreviewStats {
  row_count: number;
  groups: number;
  designator_count: number;
  total_qty: number;
}

export interface PreviewResponse {
  token: string;
  kind: ImportKind;
  detected_format: string;
  original_name: string;
  sheets: string[];
  sheet: string | null;
  header_row: number | null;
  headers: string[];
  mapping: ColumnMapping | null;
  attribute_columns: number[];
  preview_rows: PreviewRow[];
  items: PreviewRow[] | null;
  warnings: ImportWarning[];
  stats: PreviewStats;
  suggested_project_name: string;
  /** 工程图片资产（嘉立创工程包内原理图/PCB 预览图），CSV/Excel 为空数组 */
  assets: PreviewAsset[];
  /** 是否解析出可查看的 PCB 3D 模型 */
  has_board_model: boolean;
}

export interface PreviewAsset {
  key: string;
  /** schematic | pcb | panel | other */
  kind: 'schematic' | 'pcb' | 'panel' | 'other' | string;
  name: string;
  doc_uuid: string;
  mime: string;
  width: number | null;
  height: number | null;
  byte_size: number;
}

/** 添加到物料库请求项：qty 为本次入库的现有库存数量（>= 1）。 */
export interface AddToLibraryItem {
  part_id: number;
  qty: number;
}

export interface AddToLibraryRequest {
  items: AddToLibraryItem[];
}

export interface AddToLibraryResponse {
  added: number;
  skipped: number;
  parts: Part[];
}

/** 工程 PCB 3D 模型（GET /api/projects/{id}/board3d）。单位 mm，原点在板框左下角，x 向右、y 向上。 */
export interface Board3dComponent {
  cad?: {path:string; origin:[number,number]; offset:number[]; rotate:number[]; scale:number[]};
  resourceKey?: string;
  code?: string;
  model_id?: string;
  transform?: number[];
  anchor?: [number,number];
  designator: string;
  x: number;
  y: number;
  /** 逆时针角度（度） */
  rotation: number;
  side: 'top' | 'bottom' | string;
  width: number;
  /** 板面内另一个方向的尺寸（Y 方向） */
  height: number;
  /** 元件高度（mm） */
  height_mm: number;
  package?: string;
}

export interface Board3dModel {
  embedded_steps?: Record<string,string>;
  doc_uuid?: string;
  offsets?: [number, number][];
  pins?: [string, string, string][];
  pin_names?: (string | null)[];
  trace_nets?: string[];
  layers?: Record<number, string>;
  zones?: [number, string, string][];
  name?: string;
  other_boards?: Board3dModel[];
  /** 中心、宽高、旋转角、孔径、层 */
  pads?: [number, number, number, number, number, number, number][];
  /** 起点、终点、线宽、层 */
  traces?: [number, number, number, number, number, number][];
  unit: string;
  board: {
    outline: [number, number][];
    thickness: number;
    width: number;
    height: number;
  };
  components: Board3dComponent[];
}

export type ImportMode = 'create' | 'replace' | 'merge';

export interface ImportCommitRequest {
  token: string;
  sheet?: string | null;
  header_row?: number | null;
  mapping?: ColumnMapping | null;
  attribute_columns?: number[] | null;
  project: { name: string; description: string };
  mode: ImportMode;
  target_project_id?: number | null;
}

export interface ImportCommitResponse {
  project_id: number;
  project_name: string;
  mode: ImportMode;
  parts_created: number;
  parts_reused: number;
  parts_updated: number;
  lines_created: number;
  lines_merged: number;
  lines_removed: number;
  designator_count: number;
  total_qty: number;
  assets_saved: number;
  warnings: ImportWarning[];
}

// ---------------------------------------------------------------------------
// 设置与 MCP
// ---------------------------------------------------------------------------

export interface SettingsResponse {
  site_name: string;
  mcp_enabled: boolean;
  mcp_token: string;
  version: string;
  mcp_endpoint: string;
}

export interface SettingsPatch {
  site_name?: string;
  mcp_enabled?: boolean;
}

export interface McpToolInfo {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
  readOnly: boolean;
}

export interface McpInfoResponse {
  enabled: boolean;
  endpoint_path: string;
  protocol_version: string;
  server_name: string;
  server_version: string;
  tools: McpToolInfo[];
}

export interface Matching {
  code?: string | null;
  source: string;
  uploaded: boolean;
  candidates: {code:string;brand:string;model:string;package:string;description:string;reason:string}[];
}
