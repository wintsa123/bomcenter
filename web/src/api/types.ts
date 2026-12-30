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
  attributes?: Record<string, string | null>;
}

export interface PartSaveResponse {
  part: Part;
  reused: boolean;
}

export interface PartListResponse {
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
  line_count: number;
  part_count: number;
  total_qty: number;
  category_count: number;
  created_at: string;
  updated_at: string;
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
  part: Part;
}

export interface ProjectDetail {
  project: ProjectSummary;
  items: BomItem[];
}

export interface Stats {
  parts: number;
  projects: number;
  bom_items: number;
  used_parts: number;
  unused_parts: number;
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
  warnings: ImportWarning[];
}
