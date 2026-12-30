import { useMemo } from 'react';
import { AutoComplete, Button, Input, Select, Tooltip } from 'antd';
import { DeleteOutlined, PlusOutlined } from '@ant-design/icons';
import type { AttributeFacet } from '../api/types';
import {
  defaultOperatorFor,
  isNumberType,
  normalizeOperator,
  operatorsForType,
  splitConditionValues,
  type AttrCondition,
  type AttrOperator,
} from './attrFilter';
import './bom-ui.css';

export type { AttrCondition, AttrOperator } from './attrFilter';

export interface AttributeFilterProps {
  facets: AttributeFacet[];
  value: AttrCondition[];
  onChange: (next: AttrCondition[]) => void;
  compact?: boolean;
}

interface FacetOption {
  value: string;
  count: number;
}

/** 把 facet.values 归一成可选项：数值属性用 value_num 作为条件值（不带单位），并按值去重合并计数。 */
function buildFacetOptions(facet: AttributeFacet | undefined): FacetOption[] {
  if (!facet) return [];
  const counts = new Map<string, number>();
  for (const item of facet.values ?? []) {
    const raw = isNumberType(facet.data_type) && item.value_num != null ? String(item.value_num) : item.value;
    const value = String(raw ?? '').trim();
    if (!value) continue;
    counts.set(value, (counts.get(value) ?? 0) + (item.count ?? 0));
  }
  return [...counts.entries()].map(([value, count]) => ({ value, count }));
}

export default function AttributeFilter({ facets, value, onChange, compact = false }: AttributeFilterProps) {
  const conditions = useMemo(() => (Array.isArray(value) ? value : []), [value]);
  const sortedFacets = useMemo(
    () => [...(facets ?? [])].sort((a, b) => a.sort_order - b.sort_order || a.id - b.id),
    [facets],
  );
  const facetByKey = useMemo(() => new Map(sortedFacets.map((facet) => [facet.key, facet])), [sortedFacets]);
  const size = compact ? 'small' : 'middle';

  const attrOptions = useMemo(() => {
    const options = sortedFacets.map((facet) => ({
      value: facet.key,
      label: `${facet.label}${facet.unit ? `（${facet.unit}）` : ''}`,
    }));
    // 已选但不在 facets 中的属性（例如属性定义被删除）也要能正常显示
    for (const cond of conditions) {
      if (cond.key && !options.some((option) => option.value === cond.key)) {
        options.push({ value: cond.key, label: cond.key });
      }
    }
    return options;
  }, [sortedFacets, conditions]);

  const updateAt = (index: number, patch: Partial<AttrCondition>) => {
    onChange(conditions.map((cond, i) => (i === index ? { ...cond, ...patch } : cond)));
  };

  const removeAt = (index: number) => {
    onChange(conditions.filter((_, i) => i !== index));
  };

  const addCondition = () => {
    if (sortedFacets.length === 0) return;
    const used = new Set(conditions.map((cond) => cond.key));
    const next = sortedFacets.find((facet) => !used.has(facet.key)) ?? sortedFacets[0];
    onChange([...conditions, { key: next.key, op: defaultOperatorFor(next.data_type), value: '' }]);
  };

  return (
    <div className="attr-filter">
      {conditions.length === 0 ? (
        <div className="attr-filter-hint">
          {sortedFacets.length === 0
            ? '暂无可筛选的属性。'
            : '按属性筛选，例如：耐压 ≥ 16；温度系数 = X5R。点击“添加条件”开始。'}
        </div>
      ) : (
        <div className="attr-filter-rows">
          {conditions.map((cond, index) => {
            const facet = facetByKey.get(cond.key);
            const dataType = facet?.data_type;
            const numberType = isNumberType(dataType);
            const op = normalizeOperator(cond.op, dataType);
            const opOptions = operatorsForType(dataType);
            const facetOptions = buildFacetOptions(facet);

            const changeOperator = (nextOp: AttrOperator) => {
              if (nextOp === 'exists') {
                updateAt(index, { op: nextOp, value: '' });
                return;
              }
              let nextValue = cond.value;
              if (nextOp === 'in') {
                // 从单值切到多选：保留已填的值作为第一个选项
                nextValue = splitConditionValues(cond.value).join(',');
              } else if (op === 'in') {
                // 从多选切回单值：只保留第一个值
                nextValue = splitConditionValues(cond.value)[0] ?? '';
              }
              updateAt(index, { op: nextOp, value: nextValue });
            };

            return (
              <div className="attr-filter-row" key={`${index}-${cond.key}`}>
                <Select
                  className="attr-cond-key"
                  size={size}
                  value={cond.key || undefined}
                  options={attrOptions}
                  showSearch
                  optionFilterProp="label"
                  placeholder="选择属性"
                  onChange={(nextKey: string) => {
                    const nextFacet = facetByKey.get(nextKey);
                    updateAt(index, {
                      key: nextKey,
                      op: normalizeOperator(op, nextFacet?.data_type),
                      value: '',
                    });
                  }}
                />
                <Select
                  className="attr-cond-op"
                  size={size}
                  value={op}
                  options={opOptions}
                  onChange={(nextOp: AttrOperator) => changeOperator(nextOp)}
                />
                {op === 'exists' ? (
                  <span className="attr-filter-exists">属性有值即可（不限定值）</span>
                ) : op === 'in' ? (
                  <Select
                    className="attr-cond-value"
                    size={size}
                    mode="multiple"
                    allowClear
                    showSearch
                    optionFilterProp="label"
                    placeholder="选择一个或多个值"
                    value={splitConditionValues(cond.value)}
                    options={facetOptions.map((option) => ({
                      value: option.value,
                      label: `${option.value}（${option.count}）`,
                    }))}
                    onChange={(values: string[]) => updateAt(index, { value: values.join(',') })}
                  />
                ) : numberType ? (
                  <Input
                    className="attr-cond-value"
                    size={size}
                    value={cond.value}
                    inputMode="decimal"
                    placeholder={op === 'gte' ? '如 16' : op === 'lte' ? '如 100' : '数值'}
                    addonAfter={facet?.unit || undefined}
                    onChange={(event) => updateAt(index, { value: event.target.value })}
                  />
                ) : (
                  <AutoComplete
                    className="attr-cond-value"
                    size={size}
                    value={cond.value}
                    options={facetOptions.map((option) => ({
                      value: option.value,
                      label: `${option.value}（${option.count}）`,
                    }))}
                    placeholder={op === 'contains' ? '包含文本' : '值'}
                    allowClear
                    onChange={(nextValue: string) => updateAt(index, { value: nextValue ?? '' })}
                  />
                )}
                <Tooltip title="删除该条件">
                  <Button
                    size={size}
                    type="text"
                    icon={<DeleteOutlined />}
                    onClick={() => removeAt(index)}
                    aria-label="删除条件"
                  />
                </Tooltip>
              </div>
            );
          })}
        </div>
      )}
      <div className="attr-filter-actions">
        <Button
          size={size}
          icon={<PlusOutlined />}
          onClick={addCondition}
          disabled={sortedFacets.length === 0}
        >
          添加条件
        </Button>
        {conditions.length > 0 && (
          <>
            <Button size={size} onClick={() => onChange([])}>
              清空
            </Button>
            <span className="attr-filter-hint">共 {conditions.length} 个条件</span>
          </>
        )}
      </div>
    </div>
  );
}
