import { Select } from 'antd';
import type { ColumnMapping, MappingKey } from '../../api/types';
import {
  attributeColumnOptions,
  columnLabel,
  MAPPING_FIELDS,
  mappingSelectValue,
  NO_IMPORT_VALUE,
  selectValueToColumn,
} from './importFormat';
import type { MappingSelectValue } from './importFormat';

interface MappingOption {
  value: MappingSelectValue;
  label: string;
}

export interface ImportMappingPanelProps {
  headers: string[];
  mapping: ColumnMapping;
  attributeColumns: number[];
  disabled: boolean;
  onMappingChange: (key: MappingKey, column: number | null) => void;
  onAttributeColumnsChange: (columns: number[]) => void;
}

/**
 * 字段映射区：14 个 BOM 字段各对应一个列选择框（值为 0 基列索引或“（不导入）”），
 * 下方为“额外属性列”多选。
 */
export default function ImportMappingPanel({
  headers,
  mapping,
  attributeColumns,
  disabled,
  onMappingChange,
  onAttributeColumnsChange,
}: ImportMappingPanelProps) {
  const mappingOptions: MappingOption[] = [
    { value: NO_IMPORT_VALUE, label: '（不导入）' },
    ...headers.map((header, index) => ({
      value: index,
      label: columnLabel(index, header),
    })),
  ];
  const attrOptions = attributeColumnOptions(headers, mapping);

  return (
    <div className="import-mapping-panel">
      <div className="import-section-title">
        字段映射
        <span className="import-hint-inline">
          为每个 BOM 字段选择对应的列；“（不导入）”表示忽略该列
        </span>
      </div>
      <div className="import-mapping-grid">
        {MAPPING_FIELDS.map((field) => (
          <div className="import-mapping-item" key={field.key}>
            <label className="import-mapping-label" htmlFor={`import-map-${field.key}`}>
              {field.label}
            </label>
            <Select<MappingSelectValue>
              id={`import-map-${field.key}`}
              className="import-mapping-select"
              value={mappingSelectValue(mapping, field.key)}
              options={mappingOptions}
              onChange={(value) => onMappingChange(field.key, selectValueToColumn(value))}
              disabled={disabled}
              showSearch
              optionFilterProp="label"
              popupMatchSelectWidth={false}
            />
          </div>
        ))}
      </div>
      <div className="import-attribute-columns">
        <label className="import-mapping-label" htmlFor="import-attribute-columns">
          额外属性列
        </label>
        <Select<number[]>
          id="import-attribute-columns"
          mode="multiple"
          className="import-attribute-select"
          value={attributeColumns}
          options={attrOptions}
          onChange={(values) => onAttributeColumnsChange(values)}
          disabled={disabled}
          placeholder="选择要作为物料属性的列（可多选）"
          showSearch
          optionFilterProp="label"
          maxTagCount="responsive"
          allowClear
        />
        <div className="import-hint">
          选中的列会作为物料属性保存（属性名取列名）；已映射为 BOM
          字段的列排在后面，通常不需要再选为属性。
        </div>
      </div>
    </div>
  );
}
