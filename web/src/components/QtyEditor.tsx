import { useEffect, useRef, useState } from 'react';
import { InputNumber, Tooltip } from 'antd';
import { WarningOutlined } from '@ant-design/icons';
import './bom-ui.css';

export interface QtyEditorProps {
  /** 当前服务端数量（来自工程 BOM 行）。 */
  value: number;
  /** 位号数量，用于提示“位号数 ≠ 数量”。 */
  designatorCount?: number;
  /** 保存到服务端：返回 Promise 时编辑器会等待结果，失败则回退显示；成功由父组件刷新。 */
  onSave: (next: number) => Promise<void> | void;
  min?: number;
  max?: number;
  disabled?: boolean;
}

/**
 * 行内数量编辑器：
 * - 输入过程中只更新本地草稿，失焦/回车/点击步进按钮时提交；
 * - 只有值变化才调用 onSave（PATCH）；
 * - 连续修改时串行保存最后一次的值，失败自动回退；
 * - 位号数 ≠ 数量时显示橙色警告提示，但不阻止保存。
 */
export default function QtyEditor({
  value,
  designatorCount,
  onSave,
  min = 0,
  max = 1_000_000,
  disabled = false,
}: QtyEditorProps) {
  const [draft, setDraft] = useState<number | null>(value);
  const [saving, setSaving] = useState(false);
  const serverValueRef = useRef<number>(value);
  const savingRef = useRef(false);
  const queuedRef = useRef<number | null>(null);

  useEffect(() => {
    serverValueRef.current = value;
    // 保存中/有排队值时不覆盖用户的最新输入，等保存结束后再同步
    if (!savingRef.current && queuedRef.current == null) setDraft(value);
  }, [value]);

  const runSave = (next: number) => {
    savingRef.current = true;
    setSaving(true);
    Promise.resolve()
      .then(() => onSave(next))
      .then(() => {
        serverValueRef.current = next;
      })
      .catch(() => {
        // 失败：父组件已提示错误；清除排队值并回退到已知服务端值
        queuedRef.current = null;
        setDraft(serverValueRef.current);
      })
      .finally(() => {
        savingRef.current = false;
        setSaving(false);
        const queued = queuedRef.current;
        queuedRef.current = null;
        if (queued != null && queued !== serverValueRef.current) {
          runSave(queued);
        }
      });
  };

  const commit = (raw: number | null) => {
    if (raw == null || !Number.isFinite(raw)) {
      setDraft(serverValueRef.current);
      return;
    }
    const next = Math.min(max, Math.max(min, Math.round(raw)));
    setDraft(next);
    if (savingRef.current) {
      queuedRef.current = next;
      return;
    }
    if (next === serverValueRef.current) return;
    runSave(next);
  };

  const showMismatch =
    designatorCount != null && designatorCount > 0 && draft != null && designatorCount !== draft;

  return (
    <div className="qty-editor">
      <InputNumber
        size="small"
        min={min}
        max={max}
        step={1}
        precision={0}
        value={draft}
        disabled={disabled}
        aria-label="数量"
        onChange={(next) => setDraft(typeof next === 'number' ? next : null)}
        onBlur={() => commit(draft)}
        onPressEnter={() => commit(draft)}
        onStep={(next) => commit(typeof next === 'number' ? next : null)}
      />
      {showMismatch && (
        <Tooltip title={`位号数（${designatorCount}）与数量（${draft}）不一致，请确认`}>
          <WarningOutlined className="qty-warn" aria-label="位号数与数量不一致" />
        </Tooltip>
      )}
      {saving && <span className="muted" style={{ fontSize: 11 }}>…</span>}
    </div>
  );
}
