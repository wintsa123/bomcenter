import { useEffect, useMemo, useState } from 'react';
import { App, Button, InputNumber, Modal, Space, Table, Tag } from 'antd';
import type { TableColumnsType } from 'antd';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { apiPost, errorMessage } from '../api/client';
import type { AddToLibraryItem, AddToLibraryResponse, BomItem, Part, PreviewRow } from '../api/types';
import { formatCount } from './partUtils';

export interface AddToLibraryModalProps {
  open: boolean;
  single?: boolean;
  projectId?: number;
  fileRows?: PreviewRow[];
  onImport?: (quantities: number[]) => Promise<AddToLibraryResponse>;
  /** 当前工程 BOM 行（用于找出物料并汇总用量）。 */
  items: BomItem[];
  onClose: () => void;
  /** 成功入库后回调（刷新工程详情 / 物料库列表）。 */
  onDone: (response: AddToLibraryResponse) => void;
}

interface PendingPartRow {
  part_id: number;
  part: Pick<Part, 'value' | 'mpn' | 'supplier_part' | 'package'> & { stock_qty?: number };
  /** BOM 用量合计（按 part_id 汇总各行 qty）。 */
  bomQty: number;
  /** 各行位号合并显示。 */
  designators: string;
  /** 入库数量（用户可改）。 */
  qty: number | null;
}

const MAX_SETS = 100_000;
const MAX_QTY = 1_000_000;

function mergeDesignators(existing: string, incoming: string): string {
  const items = new Set<string>();
  for (const src of [existing, incoming]) {
    for (const token of src.split(',')) {
      const t = token.trim();
      if (t) items.add(t);
    }
  }
  return [...items].join(',');
}

/** 将 BOM 行中物料按 part_id 汇总。 */
function buildPendingRows(items: BomItem[]): PendingPartRow[] {
  const map = new Map<number, PendingPartRow>();
  for (const item of items) {
    if (!item.part) continue;
    const existing = map.get(item.part_id);
    if (existing) {
      existing.bomQty += item.qty;
      existing.designators = mergeDesignators(existing.designators, item.designators || '');

    } else {
      map.set(item.part_id, {
        part_id: item.part_id,
        part: item.part,
        bomQty: item.qty,
        designators: (item.designators || '').trim(),
        qty: null,
      });
    }
  }
  return [...map.values()];
}


export default function AddToLibraryModal({
  open,
  projectId, fileRows, onImport, single = false,
  items,
  onClose,
  onDone,
}: AddToLibraryModalProps) {
  const { message } = App.useApp();
  const queryClient = useQueryClient();
  const [rows, setRows] = useState<PendingPartRow[]>([]);
  const [selected, setSelected] = useState<React.Key[]>([]);
  const [sets, setSets] = useState<number | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);

  // 打开时按当前 BOM 重建列表
  useEffect(() => {
    if (!open) return;
    const pending = fileRows?.map((part, part_id) => ({
      part_id, part, designators: part.designators, bomQty: part.qty, qty: null,
    })) ?? buildPendingRows(items);
    setRows(pending);
    setSelected(pending.map((row) => row.part_id));
    setSets(null);
    setSubmitError(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, projectId]);

  const chosen = useMemo(() => {
    const ids = new Set(selected);
    return rows.filter((row) => ids.has(row.part_id) && row.qty != null && row.qty !== 0);
  }, [rows, selected]);

  const applySets = (n: number | null) => {
    setSets(n);
    setRows(prev => prev.map(row => ({ ...row, qty: n && row.bomQty ? n * row.bomQty : null })));
  };

  const updateQty = (partId: number, qty: number | null) => {
    setRows((prev) =>
      prev.map((row) => (row.part_id === partId ? { ...row, qty } : row)),
    );
  };

  const mutation = useMutation<AddToLibraryResponse, unknown, AddToLibraryItem[]>({
    mutationFn: (payloadItems) => onImport
      ? onImport(rows.map(row => chosen.includes(row) ? row.qty ?? 0 : 0))
      :
      apiPost<AddToLibraryResponse>(`projects/${projectId}/parts/add-to-library`, {
        items: payloadItems, restock: true,
      }),
    onSuccess: (response) => {
      message.success(
        `已入库 ${response.added} 个物料${response.skipped > 0 ? `（${response.skipped} 个已入库被跳过）` : ''}`,
      );
      // 刷新相关缓存（工程详情、工程列表、物料库、统计/分面）
      queryClient.invalidateQueries({ queryKey: ['project'] });
      queryClient.invalidateQueries({ queryKey: ['projects'] });
      queryClient.invalidateQueries({ queryKey: ['parts'] });
      queryClient.invalidateQueries({ queryKey: ['part'] });
      queryClient.invalidateQueries({ queryKey: ['facets'] });
      queryClient.invalidateQueries({ queryKey: ['categories'] });
      onDone(response);
    },
    onError: (error) => {
      setSubmitError(errorMessage(error));
    },
  });

  const handleConfirm = () => {
    setSubmitError(null);
    if (!chosen.length) return;
    const payload: AddToLibraryItem[] = chosen.map((row) => ({
      part_id: row.part_id,
      qty: row.qty!,
    }));
    mutation.mutate(payload);
  };

  const totalQty = useMemo(
    () => chosen.reduce((sum, row) => sum + (row.qty ?? 0), 0),
    [chosen],
  );

  const columns: TableColumnsType<PendingPartRow> = [
    {
      title: '位号',
      key: 'designators',
      width: 150,
      render: (_v, record) => (
        <span className="bom-designators" title={record.designators}>
          {record.designators || '—'}
        </span>
      ),
    },
    {
      title: '数值 / 型号',
      key: 'value',
      width: 200,
      render: (_v, record) => {
        const part = record.part;
        return (
          <div className="bom-part-cell">
            <div className="part-cell-value">{part.value || '（无型号）'}</div>
            {part.mpn && <div className="part-cell-desc">{part.mpn}</div>}
          </div>
        );
      },
    },
    {
      title: '封装',
      key: 'package',
      width: 100,
      render: (_v, record) => record.part.package || <span className="muted">—</span>,
    },
    {
      title: '立创料号',
      key: 'supplier_part',
      width: 110,
      render: (_v, record) =>
        record.part.supplier_part ? (
          <span className="part-number">{record.part.supplier_part}</span>
        ) : (
          <span className="muted">—</span>
        ),
    },
    {
      title: 'BOM 用量',
      key: 'bomQty',
      width: 90,
      align: 'right',
      render: (_v, record) => formatCount(record.bomQty),
    },
    {
      title: '当前库存',
      key: 'stock',
      width: 90,
      align: 'right',
      render: (_v, record) => (
        <span className={(record.part.stock_qty ?? 0) > 0 ? undefined : 'muted'}>
          {record.part.stock_qty == null ? '—' : formatCount(record.part.stock_qty)}
        </span>
      ),
    },
    {
      title: '入库数量',
      key: 'qty',
      width: 150,
      render: (_v, record) => (
        <InputNumber
          min={0}
          placeholder="跳过"
          precision={0}
          value={record.qty}
          onChange={(value) => updateQty(record.part_id, value)}
          style={{ width: '100%' }}
          aria-label="入库数量"
        />
      ),
    },
  ];

  return (
    <Modal
      open={open}
      title={single ? "单项入库" : "BOM 导入物料库"}
      width={single ? 410 : 980}
      maskClosable={!mutation.isPending}
      keyboard={!mutation.isPending}
      onCancel={() => {
        if (!mutation.isPending) onClose();
      }}
      footer={[
        <Button key="cancel" onClick={onClose} disabled={mutation.isPending}>
          取消
        </Button>,
        <Button
          key="confirm"
          type="primary"
          loading={mutation.isPending}
          disabled={!chosen.length || chosen.some(r => !Number.isSafeInteger(r.qty) || r.qty! < 1 || r.qty! > MAX_QTY)}
          onClick={handleConfirm}
        >
          确认入库{!single && `（${chosen.length}）`}
        </Button>,
      ]}
    >
      {submitError && (
        <div style={{ marginBottom: 12, color: '#dc2626' }}>
          <Tag color="error">错误</Tag>
          {submitError}
        </div>
      )}
      {single ? rows[0] && (
        <Space direction="vertical" size={12} style={{ width: '100%' }}>
          <strong>{rows[0].part.value} · {rows[0].part.package} {rows[0].part.mpn}</strong>
          <span>当前库存 {formatCount(rows[0].part.stock_qty ?? 0)} 件</span>
          <InputNumber autoFocus min={1} max={MAX_QTY} precision={0} aria-label="入库数量"
            placeholder="请输入本次入库数量" addonAfter="件" style={{ width: '100%' }}
            value={rows[0].qty} onChange={value => updateQty(rows[0].part_id, value)} />
        </Space>
      ) : <>
      <p>输入套数自动填充，也可逐项填写实物数量。留空或填 0 跳过，每项最多 100 万件，已有库存累加。</p>
      <div className="add-to-library-toolbar">
        <Space wrap size={8}>
          <span className="muted">按套数填充：</span>
          <InputNumber
            min={1}
            max={MAX_SETS}
            precision={0}
            value={sets}
            onChange={applySets}
            style={{ width: 110 }}
            aria-label="套数"
          />
          <Button onClick={() => applySets(null)}>清空数量</Button>
          <span className="muted">
            本次 {chosen.length} / {rows.length} 种，合计入库 {formatCount(totalQty)} 件
          </span>
        </Space>
      </div>
      {rows.length === 0 ? (
        <div className="add-to-library-empty muted">没有可入库的物料。</div>
      ) : (
        <Table<PendingPartRow>
          className="add-to-library-table"
          rowKey="part_id"
          rowSelection={{ selectedRowKeys: selected, onChange: setSelected }}
          size="small"
          bordered
          pagination={rows.length > 50 ? { pageSize: 50, showSizeChanger: false } : false}
          columns={columns}
          dataSource={rows}
          scroll={{ x: 960, y: 420 }}
        />
      )}
      </>}
    </Modal>
  );
}
