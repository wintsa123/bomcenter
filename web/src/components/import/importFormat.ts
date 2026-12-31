// 导入向导的纯函数/常量：字段映射定义、规范化、列选项、格式化等。
import type {
  ColumnMapping,
  ImportMode,
  MappingKey,
  PreviewResponse,
  ProjectSummary,
} from '../../api/types';

/** 上传控件 accept：表格、嘉立创工程与相关压缩包。 */
export const ACCEPT_IMPORT_FILES =
  '.json,.tsv,.csv,.xlsx,.xls,.xlsb,.ods,.epro2,.epro,.eprj3,.zip,.esch,.esch2,' +
  // KiCad 6+ / Eagle / Altium / OrCAD / PADS / DipTrace / CADSTAR / LTspice 等
  '.kicad_pcb,.kicad_sch,.kicad_pro,.sch,.brd,.schdoc,.pcbdoc,.prjpcb,' +
  '.fz,.fzz,.xml,.ipc2581,.net,.tel,.ascnet,.dsn,.asc,.dip,.dch,.csa,.cpa,.ltspice,.pcb,.pcb2,.sol,.fab,.prj,.pcad';

/** 后端限制单文件不超过 32 MB，前端提前拦截并提示。 */
export const MAX_IMPORT_BYTES = 32 * 1024 * 1024;

export const PREVIEW_ROW_LIMIT = 20;
export const JLC_ITEM_LIMIT = 200;

export interface MappingFieldDef {
  key: MappingKey;
  label: string;
}

/** 字段映射顺序与中文名（与后端 ColumnMapping 的 14 个字段一一对应）。 */
export const MAPPING_FIELDS: MappingFieldDef[] = [
  { key: 'designator', label: '位号' },
  { key: 'qty', label: '数量' },
  { key: 'value', label: '数值或型号' },
  { key: 'package', label: '封装' },
  { key: 'mpn', label: '厂家型号' },
  { key: 'manufacturer', label: '品牌/厂家' },
  { key: 'supplier', label: '供应商' },
  { key: 'supplier_part', label: '立创料号' },
  { key: 'assembly', label: '装配' },
  { key: 'confirm_status', label: '确认状态' },
  { key: 'note', label: '备注' },
  { key: 'description', label: '描述' },
  { key: 'datasheet_url', label: '数据手册' },
  { key: 'category', label: '分类' },
];

export const IMPORT_MODE_LABELS: Record<ImportMode, string> = {
  create: '导入为新工程',
  replace: '覆盖已有工程',
  merge: '合并追加',
};

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB'];
  const exponent = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** exponent;
  const rounded = exponent === 0 || value >= 10 ? Math.round(value) : Number(value.toFixed(1));
  return `${rounded} ${units[exponent]}`;
}

function isValidColumn(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0;
}

/** 规范化 mapping：14 个字段全部补全，非法值归为 null。 */
export function normalizeMapping(input: ColumnMapping | null | undefined): ColumnMapping {
  const out: ColumnMapping = {};
  for (const field of MAPPING_FIELDS) {
    const value = input ? input[field.key] : null;
    out[field.key] = isValidColumn(value) ? value : null;
  }
  return out;
}

/** 规范化属性列：去重、过滤非法值、升序。 */
export function normalizeAttributeColumns(input: number[] | null | undefined): number[] {
  if (!input || input.length === 0) return [];
  const unique = new Set<number>();
  for (const value of input) {
    if (isValidColumn(value)) unique.add(value);
  }
  return Array.from(unique).sort((a, b) => a - b);
}

/**
 * 提交用的 mapping：显式写出 14 个字段，值为数字列索引或 null。
 * 不发送 undefined，也不发送字符串列索引。
 */
export function mappingForCommit(mapping: ColumnMapping): ColumnMapping {
  return normalizeMapping(mapping);
}

/** “（不导入）”在 Select 中的取值（antd Select 的 value 用字符串 '' 表示未选择）。 */
export const NO_IMPORT_VALUE = '' as const;
export type MappingSelectValue = number | typeof NO_IMPORT_VALUE;

export function mappingSelectValue(mapping: ColumnMapping, key: MappingKey): MappingSelectValue {
  const value = mapping[key];
  return isValidColumn(value) ? value : NO_IMPORT_VALUE;
}

export function selectValueToColumn(value: MappingSelectValue): number | null {
  return isValidColumn(value) ? value : null;
}

/** 列标签：`{0 基索引}: {表头}`。 */
export function columnLabel(index: number, header: string | undefined): string {
  const text = (header ?? '').trim();
  return `${index}: ${text === '' ? '（空列）' : header}`;
}

export function usedMappingColumns(mapping: ColumnMapping): Set<number> {
  const used = new Set<number>();
  for (const field of MAPPING_FIELDS) {
    const value = mapping[field.key];
    if (isValidColumn(value)) used.add(value);
  }
  return used;
}

export interface ColumnOption {
  value: number;
  label: string;
}

/** 额外属性列候选：未映射的列排前面，已映射的列标注后置。 */
export function attributeColumnOptions(headers: string[], mapping: ColumnMapping): ColumnOption[] {
  const used = usedMappingColumns(mapping);
  return headers
    .map((header, index) => {
      const isUsed = used.has(index);
      return {
        value: index,
        label: isUsed ? `${columnLabel(index, header)}（已映射）` : columnLabel(index, header),
        isUsed,
      };
    })
    .sort((a, b) => Number(a.isUsed) - Number(b.isUsed) || a.value - b.value)
    .map(({ value, label }) => ({ value, label }));
}

/** 属性摘要：`k=v` 用中文分号拼接。 */
export function formatAttributes(attributes: Record<string, string> | null | undefined): string {
  if (!attributes) return '';
  return Object.entries(attributes)
    .filter(([, value]) => value !== '')
    .map(([key, value]) => `${key}=${value}`)
    .join('；');
}

export function normalizeProjectName(name: string): string {
  return name.trim().toLowerCase();
}

/** 大小写不敏感、忽略首尾空白地查找同名工程。 */
export function findProjectByName(
  projects: ProjectSummary[],
  name: string,
): ProjectSummary | undefined {
  const target = normalizeProjectName(name);
  if (target === '') return undefined;
  return projects.find((project) => normalizeProjectName(project.name) === target);
}

export function isTablePreview(preview: PreviewResponse): boolean {
  return preview.kind === 'table';
}

/** 表格类要求表头与预览行都非空；嘉立创工程类要求 items 非空。 */
export function isPreviewRowListEmpty(preview: PreviewResponse): boolean {
  if (isTablePreview(preview)) {
    return preview.headers.length === 0 || preview.preview_rows.length === 0;
  }
  return (preview.items?.length ?? 0) === 0;
}

/** 从 409 PROJECT_NAME_EXISTS 的错误对象里读取 details.existing_project_id。 */
export function existingProjectIdFromError(error: unknown): number | null {
  if (typeof error !== 'object' || error === null || !('details' in error)) return null;
  const details = (error as { details?: unknown }).details;
  if (typeof details !== 'object' || details === null || !('existing_project_id' in details)) {
    return null;
  }
  const value = (details as { existing_project_id?: unknown }).existing_project_id;
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

// 识别格式展示名（与来源类型标签一致）：从 partUtils 统一导出，方便导入向导复用。
export { detectedFormatLabel } from '../partUtils';
