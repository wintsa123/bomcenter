import { useEffect, useMemo, useState } from 'react';
import { App, Button, InputNumber, Modal, Space, Table, Tag, Tooltip } from 'antd';
import type { TableColumnsType } from 'antd';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { apiPost, errorMessage } from '../api/client';
import type { AddToLibraryItem, AddToLibraryResponse, BomItem, Part } from '../api/types';
import { formatCount } from './partUtils';

export interface AddToLibraryModalProps {
  open: boolean;
  projectId: number;
  /** 当前工程 BOM 行（用于找出未入库物料并汇总用量）。 */
  items: BomItem[];
  onClose: () => void;
  /** 成功入库后回调（刷新工程详情 / 物料库列表）。 */
  onDone: (response: AddToLibraryResponse) => void;
}

interface PendingPartRow {
  part_id: number;
  part: Part;
  /** BOM 用量合计（按 part_id 汇总各行 qty）。 */
  bomQty: number;
  /** 各行位号合并显示。 */
  designators: string;
  /** 入库数量（用户可改）。 */
  qty: number;
  /** 默认入库数量（= BOM 用量），按套数填充时也会更新。 */
  defaultQty: number;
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

/** 将 BOM 行中未入库物料按 part_id 汇总。 */
function buildPendingRows(items: BomItem[]): PendingPartRow[] {
  const map = new Map<number, PendingPartRow>();
  for (const item of items) {
    if (!item.part || item.part.in_library) continue;
    const existing = map.get(item.part_id);
    if (existing) {
      existing.bomQty += item.qty;
      existing.designators = mergeDesignators(existing.designators, item.designators || '');
      existing.defaultQty = existing.bomQty;
      existing.qty = existing.bomQty;
    } else {
      map.set(item.part_id, {
        part_id: item.part_id,
        part: item.part,
        bomQty: item.qty,
        designators: (item.designators || '').trim(),
        qty: item.qty > 0 ? item.qty : 1,
        defaultQty: item.qty > 0 ? item.qty : 1,
      });
    }
  }
  return [...map.values()];
}

/**
 * 「添加到物料库」弹窗：
 * - 只列出当前工程 BOM 中尚未入库（`part.in_library === false`）的物料；
 * - 每颗物料可单独填「入库数量」（默认 = BOM 用量）；
 * - 顶部可按「套数」一键填充：入库数量 = BOM 用量 × 套数；
 * - 确认后调用 `POST /api/projects/{id}/parts/add-to-library`。
 */
export default function AddToLibraryModal({
  open,
  projectId,
  items,
  onClose,
  onDone,
}: AddToLibraryModalProps) {
  const { message } = App.useApp();
  const queryClient = useQueryClient();
  const [rows, setRows] = useState<PendingPartRow[]>([]);
  const [selected, setSelected] = useState<React.Key[]>([]);
  const [sets, setSets] = useState<number>(1);
  const [submitError, setSubmitError] = useState<string | null>(null);

  // 打开时按当前 BOM 重建列表（并按 BOM 用量作为默认入库数量）
  useEffect(() => {
    if (!open) return;
    const pending = buildPendingRows(items);
    setRows(pending);
    setSelected(pending.filter((row) => row.bomQty > 0).map((row) => row.part_id));
    setSets(1);
    setSubmitError(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, projectId]);

  const chosen = useMemo(() => {
    const ids = new Set(selected);
    return rows.filter((row) => ids.has(row.part_id));
  }, [rows, selected]);

  const applySets = () => {
    const n = Number.isFinite(sets) ? Math.min(Math.max(Math.floor(sets), 1), MAX_SETS) : 1;
    setRows((prev) =>
      prev.map((row) => {
        const next = Math.min(Math.max(row.bomQty * n, 1), MAX_QTY);
        return { ...row, qty: next, defaultQty: row.bomQty };
      }),
    );
  };

  const resetToBomQty = () => {
    setRows((prev) => prev.map((row) => ({ ...row, qty: row.defaultQty })));
  };

  const updateQty = (partId: number, qty: number | null) => {
    setRows((prev) =>
      prev.map((row) => (row.part_id === partId ? { ...row, qty: qty ?? 1 } : row)),
    );
  };

  const mutation = useMutation<AddToLibraryResponse, unknown, AddToLibraryItem[]>({
    mutationFn: (payloadItems) =>
      apiPost<AddToLibraryResponse>(`projects/${projectId}/parts/add-to-library`, {
        items: payloadItems,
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
      qty: Math.min(Math.max(Math.floor(row.qty || 1), 1), MAX_QTY),
    }));
    mutation.mutate(payload);
  };

  const totalQty = useMemo(
    () => chosen.reduce((sum, row) => sum + Math.max(1, Math.floor(row.qty || 1)), 0),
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
        <span className={record.part.stock_qty > 0 ? undefined : 'muted'}>
          {formatCount(record.part.stock_qty)}
        </span>
      ),
    },
    {
      title: '入库数量',
      key: 'qty',
      width: 150,
      render: (_v, record) => (
        <InputNumber
          min={1}
          max={MAX_QTY}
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
      title="BOM 导入物料库"
      width={980}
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
          disabled={!chosen.length}
          onClick={handleConfirm}
        >
          确认入库（{chosen.length}）
        </Button>,
      ]}
    >
      {submitError && (
        <div style={{ marginBottom: 12, color: '#dc2626' }}>
          <Tag color="error">错误</Tag>
          {submitError}
        </div>
      )}
      <div className="add-to-library-toolbar">
        <Space wrap size={8}>
          <span className="muted">按套数填充：</span>
          <InputNumber
            min={1}
            max={MAX_SETS}
            precision={0}
            value={sets}
            onChange={(value) => setSets(value ?? 1)}
            style={{ width: 110 }}
            aria-label="套数"
          />
          <Tooltip title="入库数量 = BOM 用量 × 套数（每个物料至少 1）">
            <Button type="primary" ghost onClick={applySets}>
              按套数填充
            </Button>
          </Tooltip>
          <Button onClick={resetToBomQty}>重置为 BOM 用量</Button>
          <span className="muted">
            已选 {chosen.length} / {rows.length} 种，合计入库 {formatCount(totalQty)} 件
          </span>
        </Space>
      </div>
      {rows.length === 0 ? (
        <div className="add-to-library-empty muted">当前工程 BOM 中的所有物料都已加入物料库。</div>
      ) : (
        <Table<PendingPartRow>
          className="add-to-library-table"
          rowKey="part_id"
          rowSelection={{ selectedRowKeys: selected, onChange: setSelected }}
          size="small"
          bordered
          pagination={false}
          columns={columns}
          dataSource={rows}
          scroll={{ x: 960, y: 420 }}
        />
      )}
    </Modal>
  );
}
