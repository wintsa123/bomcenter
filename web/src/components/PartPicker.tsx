import { useEffect, useMemo, useState } from 'react';
import { Empty, Select, Spin } from 'antd';
import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { apiGet } from '../api/client';
import type { Part, PartListResponse } from '../api/types';
import './bom-ui.css';

export interface PartPickerProps {
  value?: number;
  onChange: (partId: number | undefined) => void;
  placeholder?: string;
  disabled?: boolean;
}

function useDebouncedValue<T>(value: T, delay: number): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const timer = window.setTimeout(() => setDebounced(value), delay);
    return () => window.clearTimeout(timer);
  }, [value, delay]);
  return debounced;
}

/**
 * 物料远程选择器：按关键词搜索物料库（防抖 250ms，取前 20 条）。
 * 选项展示 数值/型号 + 封装 + 厂家 + 料号 + 使用工程数；已选物料会单独解析出标签。
 */
export default function PartPicker({ value, onChange, placeholder, disabled = false }: PartPickerProps) {
  const [search, setSearch] = useState('');
  const [dropdownOpen, setDropdownOpen] = useState(false);
  const debouncedSearch = useDebouncedValue(search, 250);
  const keyword = debouncedSearch.trim() || undefined;

  const listQuery = useQuery<PartListResponse>({
    queryKey: ['parts', { q: keyword, page_size: 20 }],
    queryFn: () => apiGet<PartListResponse>('parts', { q: keyword, page_size: 20 }),
    enabled: dropdownOpen,
    placeholderData: keepPreviousData,
  });

  // 已选物料的标签解析（复用 ['part', id] 缓存）
  const selectedQuery = useQuery<Part>({
    queryKey: ['part', value],
    queryFn: () => apiGet<Part>(`parts/${value}`),
    enabled: value != null,
    staleTime: 30_000,
  });

  const parts = useMemo(() => {
    const map = new Map<number, Part>();
    for (const part of listQuery.data?.items ?? []) map.set(part.id, part);
    if (selectedQuery.data) map.set(selectedQuery.data.id, selectedQuery.data);
    return [...map.values()];
  }, [listQuery.data, selectedQuery.data]);

  const partById = useMemo(() => new Map(parts.map((part) => [part.id, part])), [parts]);

  const options = useMemo(
    () =>
      parts.map((part) => ({
        value: part.id,
        label: `${part.value || '（无型号）'}${part.package ? ` · ${part.package}` : ''}${
          part.mpn ? ` · ${part.mpn}` : ''
        }`,
      })),
    [parts],
  );

  return (
    <Select<number>
      showSearch
      allowClear
      value={value}
      disabled={disabled}
      onChange={(next) => onChange(next ?? undefined)}
      onSearch={(text) => setSearch(text)}
      searchValue={search}
      onOpenChange={(nextOpen) => {
        setDropdownOpen(nextOpen);
        if (!nextOpen) setSearch('');
      }}
      filterOption={false}
      placeholder={placeholder ?? '搜索物料：型号 / 封装 / 厂家 / 料号'}
      loading={listQuery.isFetching}
      options={options}
      optionRender={(option) => {
        const part = partById.get(Number(option.value));
        if (!part) return option.label;
        return (
          <div className="part-picker-option">
            <div className="part-picker-option-main">
              <span className="part-picker-option-value">{part.value || '（无型号）'}</span>
              {part.package && <span className="part-picker-tag">{part.package}</span>}
              <span className="part-picker-option-meta">{part.manufacturer || '未知厂家'}</span>
            </div>
            <div className="part-picker-option-sub">
              {part.supplier_part && <span>料号 {part.supplier_part}</span>}
              {part.mpn && <span>MPN {part.mpn}</span>}
              <span>用于 {(part.usage ?? []).length} 个工程</span>
            </div>
          </div>
        );
      }}
      labelRender={(item) => {
        const part = partById.get(Number(item.value));
        if (!part) return item.value == null ? '' : String(item.value);
        return `${part.value || '（无型号）'}${part.package ? ` · ${part.package}` : ''}${
          part.supplier_part ? ` · ${part.supplier_part}` : ''
        }`;
      }}
      notFoundContent={
        listQuery.isFetching ? (
          <div className="part-picker-status">
            <Spin size="small" />
            <span className="muted">搜索中…</span>
          </div>
        ) : (
          <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="未找到匹配的物料" />
        )
      }
      style={{ width: '100%' }}
      popupMatchSelectWidth={460}
    />
  );
}
