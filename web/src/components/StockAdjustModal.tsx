import { useEffect, useMemo, useState } from 'react';
import { Alert, App, Button, Input, InputNumber, Modal, Segmented } from 'antd';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { apiPut, errorMessage } from '../api/client';
import type { Part, StockUpdateRequest } from '../api/types';
import {
  formatCount,
  partDisplayName,
  stockBadgeText,
  stockStatus,
  stockStatusLabel,
} from './partUtils';
// 卡片 / 抽屉 / 库存弹窗共用一套 parts.css（Vite 会把 CSS 打进全局样式表）。
import '../pages/parts/parts.css';

export interface StockAdjustModalProps {
  open: boolean;
  /** 要调整库存的物料（现有 / 已占用 / 可用取自该对象）。 */
  part: Part | null;
  onCancel: () => void;
  /** 调整成功后回调，便于父组件同步本地持有的物料对象。 */
  onUpdated?: (part: Part) => void;
}

type AdjustMode = 'set' | 'delta';

const MODE_OPTIONS: Array<{ value: AdjustMode; label: string }> = [
  { value: 'delta', label: '增减' },
  { value: 'set', label: '设为' },
];

const QUICK_DELTAS: number[] = [-100, -10, -1, 1, 10, 100];

function isIntegerNumber(value: number | null): value is number {
  return value != null && Number.isFinite(value) && Number.isInteger(value);
}

/**
 * 库存调整弹窗：
 * - 「设为」模式 → `PUT /api/parts/{id}/stock` body `{ qty }`（绝对值，>= 0）；
 * - 「增减」模式 → body `{ delta }`（正数入库、负数出库，结果不能为负）。
 * 两种模式都可以附一条 `note`，写入库存流水备注。
 */
export default function StockAdjustModal({ open, part, onCancel, onUpdated }: StockAdjustModalProps) {
  const { message } = App.useApp();
  const queryClient = useQueryClient();

  const [mode, setMode] = useState<AdjustMode>('delta');
  const [qtyValue, setQtyValue] = useState<number | null>(0);
  const [deltaValue, setDeltaValue] = useState<number | null>(null);
  const [note, setNote] = useState('');
  const [formError, setFormError] = useState<string | null>(null);

  const partId = part?.id ?? null;

  // 打开弹窗（或切换到另一颗物料）时重置表单
  useEffect(() => {
    if (!open) return;
    setMode('delta');
    setQtyValue(part?.stock_qty ?? 0);
    setDeltaValue(null);
    setNote('');
    setFormError(null);
    // 只在打开 / 物料变化时重置，避免用户输入被 part 引用更新冲掉
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, partId]);

  const mutation = useMutation<Part, unknown, StockUpdateRequest>({
    mutationFn: (body) => apiPut<Part>(`parts/${partId}/stock`, body),
    onSuccess: (updated) => {
      queryClient.setQueryData(['part', updated.id], updated);
      queryClient.invalidateQueries({ queryKey: ['part', updated.id] });
      queryClient.invalidateQueries({ queryKey: ['parts'] });
      queryClient.invalidateQueries({ queryKey: ['facets'] });
      queryClient.invalidateQueries({ queryKey: ['projects'] });
      queryClient.invalidateQueries({ queryKey: ['project'] });
      queryClient.invalidateQueries({ queryKey: ['stock-movements', updated.id] });
      message.success(
        `库存已更新：现有 ${formatCount(updated.stock_qty)}，可用 ${formatCount(updated.available_qty)}`,
      );
      onUpdated?.(updated);
      onCancel();
    },
    onError: (error) => {
      setFormError(errorMessage(error));
    },
  });

  const currentStock = part?.stock_qty ?? 0;
  const reserved = part?.reserved_qty ?? 0;

  const previewStock = useMemo(() => {
    if (mode === 'set') return qtyValue ?? currentStock;
    return currentStock + (deltaValue ?? 0);
  }, [mode, qtyValue, deltaValue, currentStock]);

  const previewAvailable = previewStock - reserved;
  const previewStatus = stockStatus({ stock_qty: previewStock, available_qty: previewAvailable });
  const currentStatus = part ? stockStatus(part) : 'ok';

  const applyQuickDelta = (amount: number) => {
    setMode('delta');
    setFormError(null);
    setDeltaValue((prev) => {
      const base = prev ?? 0;
      return base + amount;
    });
  };

  const handleOk = () => {
    setFormError(null);
    if (partId == null) return;
    const trimmedNote = note.trim();
    if (mode === 'set') {
      if (!isIntegerNumber(qtyValue) || qtyValue < 0) {
        setFormError('请输入不小于 0 的整数库存数量');
        return;
      }
      mutation.mutate({ qty: qtyValue, note: trimmedNote || undefined });
      return;
    }
    if (!isIntegerNumber(deltaValue) || deltaValue === 0) {
      setFormError('请输入非 0 的整数增减量（正数入库、负数出库）');
      return;
    }
    if (currentStock + deltaValue < 0) {
      setFormError(
        `现有库存 ${formatCount(currentStock)}，无法减少 ${formatCount(Math.abs(deltaValue))}（库存不能调成负数）`,
      );
      return;
    }
    mutation.mutate({ delta: deltaValue, note: trimmedNote || undefined });
  };

  const handleCancel = () => {
    if (!mutation.isPending) onCancel();
  };

  return (
    <Modal
      open={open}
      title={part ? `调整库存 · ${partDisplayName(part)}` : '调整库存'}
      width={480}
      maskClosable={false}
      keyboard={!mutation.isPending}
      okText="保存"
      cancelText="取消"
      confirmLoading={mutation.isPending}
      onOk={handleOk}
      onCancel={handleCancel}
    >
      {part ? (
        <div className="stock-adjust">
          <div className="stock-adjust-current">
            <div className="stock-adjust-cell">
              <span className="stock-adjust-cell-label">现有</span>
              <span className="stock-adjust-cell-value">{formatCount(currentStock)}</span>
            </div>
            <div className="stock-adjust-cell">
              <span className="stock-adjust-cell-label">已占用</span>
              <span className="stock-adjust-cell-value">{formatCount(reserved)}</span>
            </div>
            <div className={`stock-adjust-cell stock-tone-${currentStatus}`}>
              <span className="stock-adjust-cell-label">可用</span>
              <span className="stock-adjust-cell-value">{formatCount(part.available_qty)}</span>
            </div>
            <div className="stock-adjust-status">
              <span className={`stock-badge stock-badge-${currentStatus}`}>{stockBadgeText(part)}</span>
              <span className="muted stock-adjust-status-note">{stockStatusLabel(currentStatus)}</span>
            </div>
          </div>

          <div className="stock-adjust-mode">
            <Segmented<AdjustMode>
              value={mode}
              options={MODE_OPTIONS}
              onChange={(value) => {
                setMode(value);
                setFormError(null);
              }}
            />
            <span className="muted stock-adjust-mode-hint">
              可用量 = 现有 − 已占用（已占用来自未扣减工程的 BOM 用量）
            </span>
          </div>

          {mode === 'set' ? (
            <div className="stock-adjust-field">
              <div className="stock-adjust-field-label">设为（绝对值）</div>
              <InputNumber<number>
                value={qtyValue}
                min={0}
                max={1_000_000_000}
                precision={0}
                style={{ width: '100%' }}
                placeholder="0"
                onChange={(value) => {
                  setQtyValue(value);
                  setFormError(null);
                }}
                aria-label="设为库存数量"
              />
            </div>
          ) : (
            <div className="stock-adjust-field">
              <div className="stock-adjust-field-label">增减量（正数入库、负数出库）</div>
              <InputNumber<number>
                value={deltaValue}
                min={-1_000_000_000}
                max={1_000_000_000}
                precision={0}
                style={{ width: '100%' }}
                placeholder="如 +10 或 -3"
                onChange={(value) => {
                  setDeltaValue(value);
                  setFormError(null);
                }}
                aria-label="库存增减量"
              />
              <div className="stock-adjust-quick">
                {QUICK_DELTAS.map((amount) => (
                  <Button
                    key={amount}
                    size="small"
                    type="dashed"
                    onClick={() => applyQuickDelta(amount)}
                    aria-label={`增减 ${amount}`}
                  >
                    {amount > 0 ? `+${amount}` : amount}
                  </Button>
                ))}
              </div>
            </div>
          )}

          <div className="stock-adjust-field">
            <div className="stock-adjust-field-label">备注（可选，写入库存流水）</div>
            <Input
              value={note}
              maxLength={200}
              allowClear
              placeholder="如：到货入库、盘点修正、报废出库…"
              onChange={(event) => setNote(event.target.value)}
            />
          </div>

          <div className={`stock-adjust-preview stock-tone-${previewStatus}`}>
            <span className="stock-adjust-preview-label">调整后</span>
            <span className="stock-adjust-preview-item">
              现有 <b>{formatCount(previewStock)}</b>
            </span>
            <span className="stock-adjust-preview-item stock-adjust-preview-available">
              可用 <b>{formatCount(previewAvailable)}</b>
            </span>
            {mode === 'delta' && (deltaValue ?? 0) !== 0 && (
              <span className="stock-adjust-preview-item">
                变化{' '}
                <b>
                  {(deltaValue ?? 0) > 0 ? '+' : '−'}
                  {formatCount(Math.abs(deltaValue ?? 0))}
                </b>
              </span>
            )}
          </div>

          {formError && (
            <Alert
              type="error"
              showIcon
              message={formError}
              closable
              onClose={() => setFormError(null)}
            />
          )}
        </div>
      ) : (
        <div className="muted">未选择物料</div>
      )}
    </Modal>
  );
}
