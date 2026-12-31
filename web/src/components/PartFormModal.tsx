import { useEffect, useMemo, useState } from 'react';
import { Alert, App, Button, Col, Form, Input, InputNumber, Modal, Row, Select, Tooltip } from 'antd';
import { MinusCircleOutlined, PlusOutlined } from '@ant-design/icons';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { apiPatch, apiPost, errorMessage } from '../api/client';
import type { AttributeDef, Category, Part, PartInput, PartSaveResponse } from '../api/types';
import './bom-ui.css';

export interface PartFormModalProps {
  open: boolean;
  /** 传入表示编辑，不传/为 null 表示新建。 */
  part?: Part | null;
  categories: Category[];
  attributeDefs: AttributeDef[];
  onCancel: () => void;
  onSaved: (part: Part, reused: boolean) => void;
}

interface PartFormValues {
  category_id?: number;
  value?: string;
  package?: string;
  mpn?: string;
  manufacturer?: string;
  supplier?: string;
  supplier_part?: string;
  description?: string;
  datasheet_url?: string;
  /** 现有库存（手头实物数量），0.2.0 新增 */
  stock_qty?: number | null;
}

interface AttrRow {
  key: string;
  value: string;
}

function sortDefs(defs: AttributeDef[]): AttributeDef[] {
  return [...defs].sort((a, b) => a.sort_order - b.sort_order || a.id - b.id);
}

function emptyFormValues(): PartFormValues {
  return {
    category_id: undefined,
    value: '',
    package: '',
    mpn: '',
    manufacturer: '',
    supplier: '',
    supplier_part: '',
    description: '',
    datasheet_url: '',
    stock_qty: 1,
  };
}

function formValuesFromPart(part: Part | null | undefined): PartFormValues {
  if (!part) return emptyFormValues();
  return {
    category_id: part.category_id,
    value: part.value ?? '',
    package: part.package ?? '',
    mpn: part.mpn ?? '',
    manufacturer: part.manufacturer ?? '',
    supplier: part.supplier ?? '',
    supplier_part: part.supplier_part ?? '',
    description: part.description ?? '',
    datasheet_url: part.datasheet_url ?? '',
    stock_qty: part.stock_qty ?? 0,
  };
}

function attributeRowsFromPart(part: Part | null | undefined, defs: AttributeDef[]): AttrRow[] {
  if (!part) return [];
  const order = new Map(sortDefs(defs).map((def, index) => [def.key, index]));
  return [...(part.attributes ?? [])]
    .sort(
      (a, b) =>
        (order.get(a.key) ?? Number.MAX_SAFE_INTEGER) - (order.get(b.key) ?? Number.MAX_SAFE_INTEGER),
    )
    .map((attr) => ({ key: attr.key, value: attr.value_text ?? '' }));
}

/**
 * 组装 attributes 负载：
 * - 新建：只发送已填写的属性；
 * - 编辑：已有属性未改动则不发送，被删除或清空发送 null，修改/新增发送新值。
 */
function buildAttributePayload(
  rows: AttrRow[],
  initial: Map<string, string>,
  mode: 'create' | 'edit',
): Record<string, string | null> | undefined {
  const current = new Map<string, string>();
  for (const row of rows) {
    const key = (row.key ?? '').trim();
    if (!key) continue;
    current.set(key, (row.value ?? '').trim());
  }
  const out: Record<string, string | null> = {};
  if (mode === 'create') {
    for (const [key, value] of current) {
      if (value) out[key] = value;
    }
  } else {
    for (const [key, original] of initial) {
      if (!current.has(key)) {
        out[key] = null;
        continue;
      }
      const value = current.get(key) ?? '';
      if (!value) {
        out[key] = null;
        continue;
      }
      if (value !== original.trim()) out[key] = value;
    }
    for (const [key, value] of current) {
      if (initial.has(key)) continue;
      if (value) out[key] = value;
    }
  }
  return Object.keys(out).length > 0 ? out : undefined;
}

export default function PartFormModal({
  open,
  part,
  categories,
  attributeDefs,
  onCancel,
  onSaved,
}: PartFormModalProps) {
  const { message } = App.useApp();
  const [form] = Form.useForm<PartFormValues>();
  const queryClient = useQueryClient();
  const [attrRows, setAttrRows] = useState<AttrRow[]>([]);
  const [submitError, setSubmitError] = useState<string | null>(null);

  const partId = part?.id ?? null;
  const isEdit = partId != null;

  const sortedDefs = useMemo(() => sortDefs(attributeDefs ?? []), [attributeDefs]);
  const defByKey = useMemo(() => new Map(sortedDefs.map((def) => [def.key, def])), [sortedDefs]);
  const initialAttrMap = useMemo(() => {
    const map = new Map<string, string>();
    if (part) {
      for (const attr of part.attributes ?? []) map.set(attr.key, attr.value_text ?? '');
    }
    return map;
  }, [part]);

  // 打开时重置表单与属性行（part 为打开时的快照，编辑保存后父组件会关闭弹窗）
  useEffect(() => {
    if (!open) return;
    setSubmitError(null);
    form.setFieldsValue(formValuesFromPart(part));
    setAttrRows(attributeRowsFromPart(part, attributeDefs));
    // 仅依赖 open 与 part 身份；属性定义异步到达时不重置用户已编辑的行
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, partId]);

  const mutation = useMutation<PartSaveResponse, unknown, PartInput>({
    mutationFn: (payload) =>
      isEdit
        ? apiPatch<PartSaveResponse>(`parts/${partId}`, payload)
        : apiPost<PartSaveResponse>('parts', payload),
    onSuccess: (response) => {
      const saved = response.part;
      queryClient.setQueryData(['part', saved.id], saved);
      queryClient.invalidateQueries({ queryKey: ['facets'] });
      queryClient.invalidateQueries({ queryKey: ['parts'] });
      queryClient.invalidateQueries({ queryKey: ['projects'] });
      queryClient.invalidateQueries({ queryKey: ['project'] });
      queryClient.invalidateQueries({ queryKey: ['categories'] });
      queryClient.invalidateQueries({ queryKey: ['attributes'] });
      onSaved(saved, response.reused);
    },
    onError: (error) => {
      setSubmitError(errorMessage(error));
    },
  });

  const handleCancel = () => {
    if (!mutation.isPending) onCancel();
  };

  const addAttrRow = () => {
    if (sortedDefs.length === 0) {
      message.info('暂无属性定义，请先到“分类与属性”页添加');
      return;
    }
    const used = new Set(attrRows.map((row) => row.key));
    const next = sortedDefs.find((def) => !used.has(def.key));
    if (!next) {
      message.info('所有属性都已添加');
      return;
    }
    setAttrRows((prev) => [...prev, { key: next.key, value: '' }]);
  };

  const hasUnusedDef = sortedDefs.some((def) => !attrRows.some((row) => row.key === def.key));

  const handleFinish = (values: PartFormValues) => {
    setSubmitError(null);
    const trim = (input: string | undefined) => (input ?? '').trim();
    if (values.category_id == null) {
      form.setFields([{ name: 'category_id', errors: ['请选择分类'] }]);
      return;
    }
    // 现有库存：整数且不小于 0（InputNumber 已限制 min=0，这里再兜底一次）
    const rawStock = values.stock_qty;
    const stockQty =
      typeof rawStock === 'number' && Number.isFinite(rawStock) ? Math.max(0, Math.trunc(rawStock)) : 0;
    const fields = {
      category_id: values.category_id,
      value: trim(values.value),
      package: trim(values.package),
      mpn: trim(values.mpn),
      manufacturer: trim(values.manufacturer),
      supplier: trim(values.supplier),
      supplier_part: trim(values.supplier_part),
      description: trim(values.description),
      datasheet_url: trim(values.datasheet_url),
      stock_qty: stockQty,
    };
    if (!fields.value && !fields.mpn && !fields.supplier_part) {
      form.setFields([{ name: 'value', errors: ['数值/型号、厂家型号、立创料号至少填写一项'] }]);
      return;
    }
    const payload: PartInput = { ...fields };
    const attributes = buildAttributePayload(attrRows, initialAttrMap, isEdit ? 'edit' : 'create');
    if (attributes) payload.attributes = attributes;
    mutation.mutate(payload);
  };

  return (
    <Modal
      open={open}
      title={isEdit ? '编辑物料' : '新增物料'}
      width={760}
      forceRender
      maskClosable={false}
      keyboard={!mutation.isPending}
      onCancel={handleCancel}
      footer={[
        <Button key="cancel" onClick={handleCancel} disabled={mutation.isPending}>
          取消
        </Button>,
        <Button
          key="submit"
          type="primary"
          loading={mutation.isPending}
          onClick={() => form.submit()}
        >
          保存
        </Button>,
      ]}
    >
      <Form form={form} layout="vertical" onFinish={handleFinish} initialValues={formValuesFromPart(part)}>
        {submitError && (
          <Alert
            type="error"
            showIcon
            message={submitError}
            closable
            onClose={() => setSubmitError(null)}
            style={{ marginBottom: 12 }}
          />
        )}
        <Row gutter={12}>
          <Col xs={24} sm={12}>
            <Form.Item
              label="分类"
              name="category_id"
              rules={[{ required: true, message: '请选择分类' }]}
            >
              <Select
                placeholder="选择分类"
                showSearch
                optionFilterProp="label"
                options={(categories ?? []).map((category) => ({
                  value: category.id,
                  label: category.name,
                }))}
              />
            </Form.Item>
          </Col>
          <Col xs={24} sm={12}>
            <Form.Item
              label="数值 / 型号"
              name="value"
              dependencies={['mpn', 'supplier_part']}
              rules={[
                {
                  validator: async (_rule, value: unknown) => {
                    const values = form.getFieldsValue(['mpn', 'supplier_part']);
                    const hasValue =
                      String(value ?? '').trim() ||
                      String(values.mpn ?? '').trim() ||
                      String(values.supplier_part ?? '').trim();
                    if (!hasValue) {
                      throw new Error('数值/型号、厂家型号、立创料号至少填写一项');
                    }
                  },
                },
              ]}
            >
              <Input placeholder="如 10kΩ、100nF、STM32F103C8T6" />
            </Form.Item>
          </Col>
          <Col xs={24} sm={12}>
            <Form.Item label="封装" name="package">
              <Input placeholder="如 0603、0805、LQFP-48" />
            </Form.Item>
          </Col>
          <Col xs={24} sm={12}>
            <Form.Item label="厂家型号（MPN）" name="mpn">
              <Input placeholder="如 CL10B104KB8NNNC" />
            </Form.Item>
          </Col>
          <Col xs={24} sm={12}>
            <Form.Item label="品牌 / 厂家" name="manufacturer">
              <Input placeholder="如 YAGEO、Samsung" />
            </Form.Item>
          </Col>
          <Col xs={24} sm={12}>
            <Form.Item label="供应商" name="supplier">
              <Input placeholder="如 立创商城" />
            </Form.Item>
          </Col>
          <Col xs={24} sm={12}>
            <Form.Item label="立创料号" name="supplier_part">
              <Input placeholder="如 C14663" />
            </Form.Item>
          </Col>
          <Col xs={24} sm={12}>
            <Form.Item
              label="现有库存"
              name="stock_qty"
              rules={[{ type: 'number', required: true, min: isEdit ? 0 : 1, message: isEdit ? '库存不能小于 0' : '请填写正整数库存' }]}
              extra={isEdit ? "设为 0 将自动移出物料库" : "手头实物数量"}
            >
              <InputNumber
                min={isEdit ? 0 : 1}
                max={1_000_000_000}
                precision={0}
                style={{ width: '100%' }}
                placeholder="0"
                aria-label="现有库存"
              />
            </Form.Item>
          </Col>
          <Col xs={24} sm={12}>
            <Form.Item label="数据手册链接" name="datasheet_url">
              <Input placeholder="https://…" />
            </Form.Item>
          </Col>
          <Col span={24}>
            <Form.Item label="描述" name="description">
              <Input.TextArea rows={2} placeholder="补充说明、参数摘要等" />
            </Form.Item>
          </Col>
        </Row>

        <div className="attr-editor">
          <div className="attr-editor-title">属性</div>
          {attrRows.length === 0 ? (
            <div className="attr-editor-empty">
              暂无属性。点击下方“添加属性”可补充耐压、容差、温度系数等参数。
            </div>
          ) : (
            <div className="attr-editor-rows">
              {attrRows.map((row, index) => {
                const def = defByKey.get(row.key);
                const usedByOthers = new Set(
                  attrRows.filter((_, i) => i !== index).map((item) => item.key),
                );
                const keyOptions = sortedDefs
                  .filter((item) => item.key === row.key || !usedByOthers.has(item.key))
                  .map((item) => ({
                    value: item.key,
                    label: `${item.label}${item.unit ? `（${item.unit}）` : ''}`,
                  }));
                if (!def && row.key) keyOptions.unshift({ value: row.key, label: row.key });
                const isNumber = def?.data_type === 'number';
                const updateRow = (patch: Partial<AttrRow>) => {
                  setAttrRows((prev) =>
                    prev.map((item, i) => (i === index ? { ...item, ...patch } : item)),
                  );
                };
                return (
                  <div className="attr-editor-row" key={`${row.key}-${index}`}>
                    <Select
                      className="attr-editor-key"
                      value={row.key || undefined}
                      options={keyOptions}
                      showSearch
                      optionFilterProp="label"
                      placeholder="选择属性"
                      onChange={(nextKey: string) => updateRow({ key: nextKey, value: '' })}
                    />
                    {isNumber ? (
                      <Input
                        className="attr-editor-value"
                        value={row.value}
                        addonAfter={def?.unit || undefined}
                        placeholder={def?.unit ? `数值（${def.unit}）` : '数值'}
                        onChange={(event) => updateRow({ value: event.target.value })}
                      />
                    ) : (
                      <Input
                        className="attr-editor-value"
                        value={row.value}
                        placeholder="值"
                        onChange={(event) => updateRow({ value: event.target.value })}
                      />
                    )}
                    <Tooltip title="删除该属性（保存后生效）">
                      <Button
                        type="text"
                        icon={<MinusCircleOutlined />}
                        onClick={() =>
                          setAttrRows((prev) => prev.filter((_, i) => i !== index))
                        }
                        aria-label="删除属性"
                      />
                    </Tooltip>
                  </div>
                );
              })}
            </div>
          )}
          <Button
            type="dashed"
            icon={<PlusOutlined />}
            onClick={addAttrRow}
            disabled={sortedDefs.length === 0 || !hasUnusedDef}
            block
          >
            添加属性
          </Button>
        </div>
      </Form>
    </Modal>
  );
}
