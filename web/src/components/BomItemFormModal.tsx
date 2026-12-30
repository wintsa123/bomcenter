import { useEffect, useState } from 'react';
import { Alert, App, Button, Col, Form, Input, InputNumber, Modal, Row } from 'antd';
import { PlusOutlined } from '@ant-design/icons';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { apiPatch, apiPost, errorMessage } from '../api/client';
import type { AttributeDef, BomItem, Category } from '../api/types';
import PartFormModal from './PartFormModal';
import PartPicker from './PartPicker';
import { useAttributeDefsQuery, useCategoriesQuery } from './queries';
import './bom-ui.css';

export interface BomItemFormModalProps {
  open: boolean;
  mode: 'create' | 'edit';
  projectId: number;
  /** 编辑模式下的当前 BOM 行（打开时的快照）。 */
  item?: BomItem | null;
  onCancel: () => void;
  onSaved: (item: BomItem, mode: 'create' | 'edit') => void;
}

interface BomItemFormValues {
  part_id?: number;
  designators?: string;
  qty?: number | null;
  note?: string;
  assembly?: string;
  confirm_status?: string;
}

interface PartPickerFieldProps {
  value?: number;
  onChange?: (partId: number | undefined) => void;
  onCreate: () => void;
  placeholder?: string;
}

/** Form.Item 的自定义控件：PartPicker + “新建物料”按钮。value/onChange 由 Form 注入。 */
function PartPickerField({ value, onChange, onCreate, placeholder }: PartPickerFieldProps) {
  return (
    <div className="bom-item-part-field">
      <PartPicker value={value} onChange={(partId) => onChange?.(partId)} placeholder={placeholder} />
      <Button icon={<PlusOutlined />} onClick={onCreate}>
        新建物料
      </Button>
    </div>
  );
}

/**
 * BOM 行新增/编辑弹窗：
 * - 新建：选择已有物料（PartPicker）或现场新建物料，填写位号/数量/备注/装配/确认状态；
 * - 编辑：可修改各项字段，或替换物料（同工程已有该物料时后端自动合并，返回合并后的行）。
 */
export default function BomItemFormModal({
  open,
  mode,
  projectId,
  item,
  onCancel,
  onSaved,
}: BomItemFormModalProps) {
  const { message } = App.useApp();
  const [form] = Form.useForm<BomItemFormValues>();
  const queryClient = useQueryClient();
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [partFormOpen, setPartFormOpen] = useState(false);

  const categoriesQuery = useCategoriesQuery(open || partFormOpen);
  const attributeDefsQuery = useAttributeDefsQuery(open || partFormOpen);
  const categories: Category[] = categoriesQuery.data ?? [];
  const attributeDefs: AttributeDef[] = attributeDefsQuery.data ?? [];

  const itemId = item?.id ?? null;

  useEffect(() => {
    if (!open) return;
    setSubmitError(null);
    setPartFormOpen(false);
    if (mode === 'edit' && item) {
      form.setFieldsValue({
        part_id: item.part_id,
        designators: item.designators ?? '',
        qty: item.qty,
        note: item.note ?? '',
        assembly: item.assembly ?? '',
        confirm_status: item.confirm_status ?? '',
      });
    } else {
      form.resetFields();
      form.setFieldsValue({
        part_id: undefined,
        designators: '',
        qty: null,
        note: '',
        assembly: '',
        confirm_status: '',
      });
    }
    // item 为打开时的快照，仅依赖 open / 模式 / 行 id
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, mode, itemId]);

  const mutation = useMutation<BomItem, unknown, Record<string, unknown>>({
    mutationFn: (payload) =>
      mode === 'edit' && item
        ? apiPatch<BomItem>(`projects/${projectId}/items/${item.id}`, payload)
        : apiPost<BomItem>(`projects/${projectId}/items`, payload),
    onSuccess: (saved) => {
      onSaved(saved, mode);
    },
    onError: (error) => {
      setSubmitError(errorMessage(error));
    },
  });

  const handleCancel = () => {
    if (!mutation.isPending) onCancel();
  };

  const handleFinish = (values: BomItemFormValues) => {
    setSubmitError(null);
    const trim = (input: string | undefined) => (input ?? '').trim();
    const partId = values.part_id;
    if (partId == null) {
      form.setFields([{ name: 'part_id', errors: ['请选择物料'] }]);
      return;
    }
    const normalizedQty =
      typeof values.qty === 'number' && Number.isFinite(values.qty)
        ? Math.max(0, Math.round(values.qty))
        : undefined;

    if (mode === 'edit' && item) {
      const payload: Record<string, unknown> = {
        designators: trim(values.designators),
        note: trim(values.note),
        assembly: trim(values.assembly),
        confirm_status: trim(values.confirm_status),
      };
      if (normalizedQty != null) payload.qty = normalizedQty;
      if (partId !== item.part_id) payload.part_id = partId;
      mutation.mutate(payload);
      return;
    }

    const payload: Record<string, unknown> = { part_id: partId };
    const designators = trim(values.designators);
    if (designators) payload.designators = designators;
    if (normalizedQty != null) payload.qty = normalizedQty;
    const note = trim(values.note);
    if (note) payload.note = note;
    const assembly = trim(values.assembly);
    if (assembly) payload.assembly = assembly;
    const confirmStatus = trim(values.confirm_status);
    if (confirmStatus) payload.confirm_status = confirmStatus;
    mutation.mutate(payload);
  };

  const isEdit = mode === 'edit';

  return (
    <>
      <Modal
        open={open}
        title={isEdit ? '编辑 BOM 行' : '新增 BOM 行'}
        width={680}
        forceRender
        maskClosable={false}
        keyboard={!partFormOpen && !mutation.isPending}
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
            {isEdit ? '保存' : '添加'}
          </Button>,
        ]}
      >
        <Form form={form} layout="vertical" onFinish={handleFinish}>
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
          <Form.Item
            label={isEdit ? '物料（替换）' : '物料'}
            name="part_id"
            rules={[{ required: true, message: '请选择物料' }]}
            extra={
              isEdit
                ? '选择其他物料可替换当前行；若该物料已存在于本工程的其他行，将自动合并为一行。'
                : '按型号 / 封装 / 厂家 / 料号搜索；物料库中没有？点击“新建物料”直接创建。'
            }
          >
            <PartPickerField
              onCreate={() => setPartFormOpen(true)}
              placeholder={isEdit ? '搜索并选择替换的物料' : '搜索并选择物料'}
            />
          </Form.Item>

          <Row gutter={12}>
            <Col xs={24} sm={14}>
              <Form.Item
                label="位号"
                name="designators"
                extra="多个位号用逗号分隔（如 C1,C2 或 C1-C3），保存后由后端自动整理为规范格式。"
              >
                <Input placeholder="如 C1,C2 或 C1-C3" allowClear />
              </Form.Item>
            </Col>
            <Col xs={24} sm={10}>
              <Form.Item
                label="数量"
                name="qty"
                rules={isEdit ? [{ required: true, message: '请输入数量' }] : undefined}
                extra={isEdit ? undefined : '留空时后端按位号数或 1 自动确定。'}
              >
                <InputNumber
                  min={0}
                  max={1_000_000}
                  precision={0}
                  style={{ width: '100%' }}
                  placeholder="数量"
                />
              </Form.Item>
            </Col>
            <Col xs={24} sm={12}>
              <Form.Item label="装配" name="assembly">
                <Input placeholder="如 主板 / 电源板（可选）" allowClear />
              </Form.Item>
            </Col>
            <Col xs={24} sm={12}>
              <Form.Item label="确认状态" name="confirm_status">
                <Input placeholder="如 已确认 / 待核对（可选）" allowClear />
              </Form.Item>
            </Col>
            <Col span={24}>
              <Form.Item label="备注" name="note">
                <Input.TextArea rows={2} placeholder="备注信息（可选）" />
              </Form.Item>
            </Col>
          </Row>
        </Form>
      </Modal>

      <PartFormModal
        open={partFormOpen}
        part={null}
        categories={categories}
        attributeDefs={attributeDefs}
        onCancel={() => setPartFormOpen(false)}
        onSaved={(saved, reused) => {
          setPartFormOpen(false);
          queryClient.setQueryData(['part', saved.id], saved);
          form.setFieldsValue({ part_id: saved.id });
          form.validateFields(['part_id']).catch(() => undefined);
          if (reused) message.info('已复用已有物料');
          else message.success('物料已创建并选中');
        }}
      />
    </>
  );
}
