// 属性筛选条件的类型与纯函数：与 GET /api/parts 的 `attr` 查询参数格式对应
// （`key:op:value`，op ∈ eq|ne|contains|gte|lte|in|exists；in 多值逗号分隔）。
import type { AttributeValue } from '../api/types';

export type AttrOperator = 'eq' | 'ne' | 'contains' | 'gte' | 'lte' | 'in' | 'exists';

export interface AttrCondition {
  key: string;
  op: AttrOperator;
  value: string;
}

export interface AttrOperatorOption {
  value: AttrOperator;
  label: string;
}

const NUMBER_OPERATORS: AttrOperatorOption[] = [
  { value: 'eq', label: '等于' },
  { value: 'ne', label: '不等于' },
  { value: 'gte', label: '≥' },
  { value: 'lte', label: '≤' },
  { value: 'exists', label: '有值' },
];

const TEXT_OPERATORS: AttrOperatorOption[] = [
  { value: 'eq', label: '等于' },
  { value: 'ne', label: '不等于' },
  { value: 'contains', label: '包含' },
  { value: 'in', label: '多选' },
  { value: 'exists', label: '有值' },
];

const ALL_OPERATORS: readonly AttrOperator[] = ['eq', 'ne', 'contains', 'gte', 'lte', 'in', 'exists'];

export function isNumberType(dataType: string | null | undefined): boolean {
  return dataType === 'number';
}

export function isAttrOperator(value: string): value is AttrOperator {
  return (ALL_OPERATORS as readonly string[]).includes(value);
}

export function operatorsForType(dataType: string | null | undefined): AttrOperatorOption[] {
  return isNumberType(dataType) ? NUMBER_OPERATORS : TEXT_OPERATORS;
}

export function defaultOperatorFor(_dataType: string | null | undefined): AttrOperator {
  return 'eq';
}

/** 把任意操作符收敛到当前属性类型可用的操作符；不可用时回退到“等于”。 */
export function normalizeOperator(op: string | null | undefined, dataType: string | null | undefined): AttrOperator {
  const ops = operatorsForType(dataType);
  const matched = ops.find((item) => item.value === op);
  return matched ? matched.value : 'eq';
}

/** 把逗号分隔的条件值拆成数组（用于 in 多选）。 */
export function splitConditionValues(value: string | null | undefined): string[] {
  return (value ?? '')
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean);
}

/**
 * 序列化为 GET /api/parts 的 `attr` 查询参数数组。
 * 不完整的条件（未选属性、非 exists 且值为空）会被忽略，避免把半填的条件发给后端。
 * exists 序列化为 `key:exists:true`（后端 exists 的取值必须为 true/false/1/0/yes/no；
 * 界面只提供“有值”语义，即 exists:true）。
 */
export function serializeAttrConditions(conditions: AttrCondition[] | null | undefined): string[] {
  const out: string[] = [];
  for (const cond of conditions ?? []) {
    const key = (cond.key ?? '').trim();
    if (!key || !isAttrOperator(cond.op)) continue;
    if (cond.op === 'exists') {
      out.push(`${key}:exists:true`);
      continue;
    }
    const value = (cond.value ?? '').trim();
    if (!value) continue;
    out.push(`${key}:${cond.op}:${value}`);
  }
  return out;
}

function numericEquals(a: number, b: number): boolean {
  return Math.abs(a - b) <= 1e-9 * Math.max(1, Math.abs(a), Math.abs(b));
}

/** 宽松解析条件数值：允许 `±1%`、`16V` 之类的写法，取开头的数字部分。 */
function looseNumber(raw: string): number {
  const cleaned = raw.trim().replace(/^[±+]/, '').trim();
  if (!cleaned) return NaN;
  const parsed = Number.parseFloat(cleaned);
  return Number.isFinite(parsed) ? parsed : NaN;
}

function attrNumber(attr: AttributeValue): number | null {
  if (typeof attr.value_num === 'number' && Number.isFinite(attr.value_num)) return attr.value_num;
  if (isNumberType(attr.data_type)) {
    const parsed = Number.parseFloat(attr.value_text ?? '');
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
}

/**
 * 在客户端判断物料属性是否满足筛选条件（工程 BOM 页本地筛选使用）。
 * 语义与后端 GET /api/parts 的属性筛选保持一致：
 * - 数值属性：eq/ne/gte/lte 用 value_num（缺失时回退解析 value_text）与条件数值比较；
 * - 文本属性：eq/ne/in 不区分大小写，contains 为不区分大小写的包含；
 * - exists：存在该属性且 value_text 非空（界面只提供“有值”）；
 * - ne：属性不存在也匹配（后端为 NOT EXISTS(value = ...)）；其余操作符缺属性时不匹配。
 */
export function matchesAttrConditions(attributes: AttributeValue[] | null | undefined, conditions: AttrCondition[] | null | undefined): boolean {
  if (!conditions || conditions.length === 0) return true;
  const attrs = attributes ?? [];
  return conditions.every((cond) => {
    const attr = attrs.find((item) => item.key === cond.key);
    if (cond.op === 'exists') {
      return Boolean(attr && (attr.value_text ?? '').trim() !== '');
    }
    if (!attr) return cond.op === 'ne';
    const text = (attr.value_text ?? '').trim();
    const raw = (cond.value ?? '').trim();
    if (!raw) return true;
    const textLower = text.toLowerCase();
    const rawLower = raw.toLowerCase();
    const numericAttr = isNumberType(attr.data_type) || typeof attr.value_num === 'number';
    const condNum = looseNumber(raw);
    const attrNum = attrNumber(attr);

    switch (cond.op) {
      case 'eq':
        if (numericAttr && attrNum != null && Number.isFinite(condNum)) {
          return numericEquals(attrNum, condNum);
        }
        return textLower === rawLower;
      case 'ne':
        if (numericAttr && attrNum != null && Number.isFinite(condNum)) {
          return !numericEquals(attrNum, condNum);
        }
        return textLower !== rawLower;
      case 'gte':
        if (attrNum != null && Number.isFinite(condNum)) return attrNum >= condNum;
        return textLower >= rawLower;
      case 'lte':
        if (attrNum != null && Number.isFinite(condNum)) return attrNum <= condNum;
        return textLower <= rawLower;
      case 'contains':
        return textLower.includes(rawLower);
      case 'in': {
        const options = splitConditionValues(raw);
        if (options.length === 0) return true;
        return options.some((option) => {
          if (numericAttr && attrNum != null) {
            const optNum = looseNumber(option);
            if (Number.isFinite(optNum)) return numericEquals(attrNum, optNum);
          }
          return option.toLowerCase() === textLower;
        });
      }
      default:
        return true;
    }
  });
}
