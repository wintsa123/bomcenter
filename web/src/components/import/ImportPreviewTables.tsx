import type { ReactNode } from 'react';
import { Table } from 'antd';
import type { TableColumnsType } from 'antd';
import type { PreviewRow } from '../../api/types';
import { formatAttributes, JLC_ITEM_LIMIT, PREVIEW_ROW_LIMIT } from './importFormat';

function textCell(value: string | number | null | undefined): ReactNode {
  if (value === null || value === undefined || value === '') {
    return <span className="muted">—</span>;
  }
  return String(value);
}

const previewColumns: TableColumnsType<PreviewRow> = [
  { title: '行号', dataIndex: 'row', key: 'row', width: 60, align: 'right', fixed: 'left' },
  {
    title: '位号',
    dataIndex: 'designators',
    key: 'designators',
    width: 140,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  { title: '数量', dataIndex: 'qty', key: 'qty', width: 64, align: 'right' },
  {
    title: '数值/型号',
    dataIndex: 'value',
    key: 'value',
    width: 130,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '封装',
    dataIndex: 'package',
    key: 'package',
    width: 110,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '厂家型号',
    dataIndex: 'mpn',
    key: 'mpn',
    width: 140,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '品牌/厂家',
    dataIndex: 'manufacturer',
    key: 'manufacturer',
    width: 110,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '立创料号',
    dataIndex: 'supplier_part',
    key: 'supplier_part',
    width: 110,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '分类',
    dataIndex: 'category',
    key: 'category',
    width: 100,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '属性',
    key: 'attributes',
    width: 220,
    ellipsis: true,
    render: (_value: unknown, record: PreviewRow) => textCell(formatAttributes(record.attributes)),
  },
];

const jlcColumns: TableColumnsType<PreviewRow> = [
  { title: '行号', dataIndex: 'row', key: 'row', width: 60, align: 'right', fixed: 'left' },
  {
    title: '位号',
    dataIndex: 'designators',
    key: 'designators',
    width: 160,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  { title: '数量', dataIndex: 'qty', key: 'qty', width: 64, align: 'right' },
  {
    title: '数值/型号',
    dataIndex: 'value',
    key: 'value',
    width: 140,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '封装',
    dataIndex: 'package',
    key: 'package',
    width: 120,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '厂家型号',
    dataIndex: 'mpn',
    key: 'mpn',
    width: 140,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '品牌/厂家',
    dataIndex: 'manufacturer',
    key: 'manufacturer',
    width: 110,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '立创料号',
    dataIndex: 'supplier_part',
    key: 'supplier_part',
    width: 110,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '分类',
    dataIndex: 'category',
    key: 'category',
    width: 100,
    ellipsis: true,
    render: (value: string) => textCell(value),
  },
  {
    title: '属性摘要',
    key: 'attributes',
    width: 220,
    ellipsis: true,
    render: (_value: unknown, record: PreviewRow) => textCell(formatAttributes(record.attributes)),
  },
];

function previewRowKey(record: PreviewRow, index?: number): string {
  return `${record.row}-${index ?? 0}`;
}

export interface ImportPreviewTablesProps {
  rows: PreviewRow[];
}

/** 表格类 BOM 的预览表（最多前 20 行，可横向滚动）。 */
export function ImportTablePreview({ rows }: ImportPreviewTablesProps) {
  const visible = rows.slice(0, PREVIEW_ROW_LIMIT);
  return (
    <div className="import-preview-section">
      <div className="import-section-title">
        数据预览
        <span className="import-hint-inline">
          共 {rows.length} 行，仅预览前 {visible.length} 行
        </span>
      </div>
      <Table<PreviewRow>
        className="import-preview-table"
        columns={previewColumns}
        dataSource={visible}
        rowKey={previewRowKey}
        pagination={false}
        size="small"
        scroll={{ x: 1180, y: 320 }}
      />
    </div>
  );
}

/** 嘉立创工程类 BOM 的分组行（最多前 200 行）。 */
export function ImportJlcItemsTable({ rows }: ImportPreviewTablesProps) {
  const visible = rows.slice(0, JLC_ITEM_LIMIT);
  return (
    <div className="import-preview-section">
      <div className="import-section-title">
        分组后的 BOM 行
        <span className="import-hint-inline">
          共 {rows.length} 行，仅预览前 {visible.length} 行
        </span>
      </div>
      <Table<PreviewRow>
        className="import-preview-table"
        columns={jlcColumns}
        dataSource={visible}
        rowKey={previewRowKey}
        pagination={false}
        size="small"
        scroll={{ x: 1180, y: 320 }}
      />
    </div>
  );
}
