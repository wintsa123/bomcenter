// 物料与工程的展示辅助函数（纯函数，无副作用）。
import dayjs from 'dayjs';
import type { AttributeDef, AttributeValue, Part, Usage } from '../api/types';

/** 关键属性优先级（列表/明细中的属性 chips 按此顺序优先展示）。 */
export const KEY_ATTRIBUTE_KEYS: readonly string[] = [
  'voltage_rating',
  'tolerance',
  'tempco',
  'power',
  'operating_temp',
];

/** 后端时间戳（ISO 字符串）格式化为本地时间 `YYYY-MM-DD HH:mm`。 */
export function formatDateTime(value: string | null | undefined): string {
  if (!value) return '—';
  const d = dayjs(value);
  return d.isValid() ? d.format('YYYY-MM-DD HH:mm') : value;
}

/** 千分位数字（统计值、总数等）。 */
export function formatCount(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return '0';
  return value.toLocaleString('zh-CN');
}

/** 工程来源类型的中文标签。 */
export function sourceTypeLabel(type: string | null | undefined): string {
  switch (type) {
    case 'manual':
      return '手动';
    case 'csv':
      return 'CSV';
    case 'xlsx':
    case 'xls':
      return 'Excel';
    case 'json':
      return 'JSON';
    case 'jlc_epro2':
      return '嘉立创 .epro2';
    case 'jlc_epro':
      return '嘉立创 .epro';
    case 'jlc_esch':
      return '嘉立创 .esch';
    case 'jlc_eprj3':
      return '嘉立创 .eprj3';
    default:
      return type ? type : '未知来源';
  }
}

/** 工程来源类型标签颜色。 */
export function sourceTypeColor(type: string | null | undefined): string {
  switch (type) {
    case 'csv':
      return 'blue';
    case 'xlsx':
    case 'xls':
      return 'green';
    case 'json':
      return 'purple';
    case 'jlc_epro2':
    case 'jlc_epro':
    case 'jlc_esch':
    case 'jlc_eprj3':
      return 'orange';
    default:
      return 'default';
  }
}

/** 物料在提示/确认文案中的简短名称。 */
export function partDisplayName(part: Pick<Part, 'id' | 'value' | 'mpn' | 'supplier_part'>): string {
  return part.value || part.mpn || part.supplier_part || `物料 #${part.id}`;
}

/**
 * 属性展示值：value_text 已包含单位（如 `16V`、`±1%`、`100nF`）时不重复追加 unit，
 * 否则在末尾补上属性定义里的单位（如 `16` + `V` → `16 V`）。
 */
export function displayAttrValue(attr: Pick<AttributeValue, 'value_text' | 'unit'>): string {
  const text = (attr.value_text ?? '').trim();
  if (!text) return '—';
  const unit = (attr.unit ?? '').trim();
  if (!unit) return text;
  const textLower = text.toLowerCase();
  const unitLower = unit.toLowerCase();
  if (textLower.endsWith(unitLower)) return text;
  return `${text} ${unit}`;
}

/** 按属性定义的 sort_order 排序（未定义顺序的属性排在后面，保持原有相对顺序）。 */
export function orderPartAttributes(
  attributes: AttributeValue[] | null | undefined,
  attributeDefs?: AttributeDef[] | null,
): AttributeValue[] {
  const list = attributes ?? [];
  if (!attributeDefs || attributeDefs.length === 0) return list;
  const order = new Map<string, number>();
  attributeDefs.forEach((def, index) => order.set(def.key, index));
  return list
    .map((attr, index) => ({ attr, index }))
    .sort((a, b) => {
      const oa = order.get(a.attr.key) ?? Number.MAX_SAFE_INTEGER;
      const ob = order.get(b.attr.key) ?? Number.MAX_SAFE_INTEGER;
      return oa === ob ? a.index - b.index : oa - ob;
    })
    .map((item) => item.attr);
}

/** 关键属性优先：内置 5 项按固定顺序排在前面，其余属性保持后端返回顺序。 */
export function prioritizeAttributes(attributes: AttributeValue[] | null | undefined): AttributeValue[] {
  const list = (attributes ?? []).filter((attr) => isDisplayableAttribute(attr));
  const known: AttributeValue[] = [];
  const seen = new Set<string>();
  for (const key of KEY_ATTRIBUTE_KEYS) {
    const attr = list.find((item) => item.key === key);
    if (attr) {
      known.push(attr);
      seen.add(attr.key);
    }
  }
  const rest = list.filter((attr) => !seen.has(attr.key));
  return [...known, ...rest];
}

/** 不展示：嘉立创/库内部的 JSON 结构属性、旧导入留下的噪声属性。 */
const HIDDEN_ATTRIBUTE_KEYS = new Set([
  'footprintname',
  'symbolname',
  'footprint_verification',
  'footprint verification',
]);

function isDisplayableAttribute(attr: AttributeValue): boolean {
  if (HIDDEN_ATTRIBUTE_KEYS.has(attr.key)) return false;
  const value = (attr.value_text ?? '').trim();
  if (value.startsWith('{') && value.endsWith('}')) return false;
  return true;
}

/** 属性 chips：按优先级排列后切成可见部分与折叠部分。 */
export function splitAttributeChips(
  attributes: AttributeValue[] | null | undefined,
  maxVisible: number,
): { visible: AttributeValue[]; hidden: AttributeValue[] } {
  const ordered = prioritizeAttributes(attributes);
  const limit = Math.max(0, maxVisible);
  if (ordered.length <= limit) return { visible: ordered, hidden: [] };
  return { visible: ordered.slice(0, limit), hidden: ordered.slice(limit) };
}

/** 统计位号数量（后端已把位号规范化为逗号分隔并展开范围）。 */
export function countDesignators(designators: string | null | undefined): number {
  const parts = (designators ?? '')
    .split(/[,，、;；\s]+/)
    .map((item) => item.trim())
    .filter(Boolean);
  return parts.length;
}

/**
 * 从 409 PART_IN_USE 错误的 details.projects 中提取工程名。
 * 兼容 `[{id, name}]`、`["名称"]` 与 `[{project_id, project_name}]` 几种形态。
 */
export function projectNamesFromDetails(details: unknown): string[] {
  if (!details || typeof details !== 'object') return [];
  const raw = (details as { projects?: unknown }).projects;
  if (!Array.isArray(raw)) return [];
  const names: string[] = [];
  for (const entry of raw) {
    if (typeof entry === 'string') {
      const name = entry.trim();
      if (name) names.push(name);
      continue;
    }
    if (entry && typeof entry === 'object') {
      const obj = entry as { name?: unknown; project_name?: unknown; id?: unknown; project_id?: unknown };
      const label = typeof obj.name === 'string' ? obj.name : typeof obj.project_name === 'string' ? obj.project_name : '';
      if (label.trim()) {
        names.push(label.trim());
      } else if (typeof obj.id === 'number' || typeof obj.project_id === 'number') {
        names.push(`工程 #${obj.id ?? obj.project_id}`);
      }
    }
  }
  return names;
}

// ---------------------------------------------------------------------------
// 库存展示辅助（0.2.0）
// ---------------------------------------------------------------------------

/**
 * 库存状态（决定卡片配色、徽章文案与库存条颜色）：
 * - `ok`：可用量 > 0（绿色）；
 * - `low`：现有 > 0 且可用量 = 0（被工程占满，橙色）；
 * - `over`：现有 > 0 且可用量 < 0（超占用，红色）；
 * - `out`：现有库存 <= 0（缺货，红色）。
 * 与后端 `GET /api/parts?stock=in|low|out|over` 的语义保持一致。
 */
export type StockStatus = 'ok' | 'low' | 'over' | 'out';

/** 根据现有库存与可用量判定库存状态。 */
export function stockStatus(part: Pick<Part, 'stock_qty' | 'available_qty'>): StockStatus {
  const stock = Number.isFinite(part.stock_qty) ? part.stock_qty : 0;
  const available = Number.isFinite(part.available_qty) ? part.available_qty : 0;
  if (available > 0) return 'ok';
  if (stock <= 0) return 'out';
  if (available < 0) return 'over';
  return 'low';
}

/** 库存状态的中文说明（Tooltip / 抽屉副文案）。 */
export function stockStatusLabel(status: StockStatus): string {
  switch (status) {
    case 'ok':
      return '库存充足';
    case 'low':
      return '已被工程占满';
    case 'over':
      return '工程占用超过现有库存';
    default:
      return '缺货';
  }
}

/** 卡片库存徽章文案：`可用 12` / `已占满` / `缺料 3` / `缺货`。 */
export function stockBadgeText(part: Pick<Part, 'stock_qty' | 'available_qty'>): string {
  const status = stockStatus(part);
  const available = Math.abs(Number.isFinite(part.available_qty) ? part.available_qty : 0);
  if (status === 'ok') return `可用 ${part.available_qty}`;
  if (status === 'low') return '已占满';
  if (status === 'over') return `缺料 ${available}`;
  return '缺货';
}

/** 带符号的数量变化：`+3` / `−3` / `0`（用于库存流水）。 */
export function formatSigned(value: number | null | undefined): string {
  const n = Number(value ?? 0);
  if (!Number.isFinite(n) || n === 0) return '0';
  return n > 0 ? `+${n}` : `−${Math.abs(n)}`;
}

/** 库存流水类型中文标签：set 设置 / adjust 调整 / consume 装配扣减 / unconsume 撤销扣减。 */
export function movementKindLabel(kind: string | null | undefined): string {
  switch (kind) {
    case 'set':
      return '设置';
    case 'adjust':
      return '调整';
    case 'consume':
      return '装配扣减';
    case 'unconsume':
      return '撤销扣减';
    default:
      return kind ? kind : '调整';
  }
}

/** 库存流水类型对应的 AntD Tag 预设色。 */
export function movementKindColor(kind: string | null | undefined): string {
  switch (kind) {
    case 'set':
      return 'blue';
    case 'adjust':
      return 'cyan';
    case 'consume':
      return 'orange';
    case 'unconsume':
      return 'green';
    default:
      return 'default';
  }
}

/** 分类 Tag 预设色板：按分类名稳定映射，同名同色、跨刷新不变。 */
const CATEGORY_TAG_COLORS: readonly string[] = [
  'blue',
  'cyan',
  'geekblue',
  'purple',
  'magenta',
  'green',
  'lime',
  'gold',
  'orange',
  'volcano',
];

/** 分类名 → 稳定的 AntD Tag 颜色。 */
export function categoryTagColor(name: string | null | undefined): string {
  const text = (name ?? '').trim();
  if (!text) return 'default';
  let hash = 0;
  for (let i = 0; i < text.length; i += 1) {
    hash = (hash * 31 + text.charCodeAt(i)) >>> 0;
  }
  return CATEGORY_TAG_COLORS[hash % CATEGORY_TAG_COLORS.length];
}

/**
 * 使用情况的一句话摘要（卡片 Tooltip / 抽屉使用情况共用）：
 * 用量、位号、草稿/已扣减标记。
 */
export function usageDetailText(item: Usage): string {
  const parts = [`用量 ${item.qty}`];
  if (item.designators) parts.push(`位号 ${item.designators}`);
  if (item.project_status === 'draft') parts.push('草稿工程（不占用库存）');
  if (item.consumed) parts.push('已扣减库存');
  return parts.join(' · ');
}
