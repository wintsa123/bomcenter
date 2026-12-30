import { useEffect, useRef, useState } from 'react';
import {
  Alert,
  App as AntApp,
  Col,
  Form,
  Input,
  InputNumber,
  Modal,
  Row,
  Select,
  Switch,
} from 'antd';
import { useQueryClient } from '@tanstack/react-query';
import { errorMessage } from '../../api/client';
import type { AttributeDef } from '../../api/types';
import { isFormValidationError, settingsApi } from './settingsApi';

interface AttributeFormValues {
  label: string;
  key: string;
  data_type: 'text' | 'number';
  unit: string;
  sort_order: number | null;
  filterable: boolean;
}

export interface AttributeFormModalProps {
  open: boolean;
  /** null 表示新增，否则为编辑（编辑时不允许改 key）。 */
  attribute: AttributeDef | null;
  /** 新增时的默认排序值（已有最大排序值 + 10）。 */
  defaultSortOrder: number;
  onClose: () => void;
}

export default function AttributeFormModal({
  open,
  attribute,
  defaultSortOrder,
  onClose,
}: AttributeFormModalProps) {
  const { message } = AntApp.useApp();
  const queryClient = useQueryClient();
  const [form] = Form.useForm<AttributeFormValues>();
  const [saving, setSaving] = useState(false);
  const editing = attribute !== null;
  const defaultSortRef = useRef(defaultSortOrder);
  defaultSortRef.current = defaultSortOrder;

  useEffect(() => {
    if (!open) return;
    setSaving(false);
    form.resetFields();
    form.setFieldsValue(
      attribute
        ? {
            label: attribute.label,
            key: attribute.key,
            data_type: attribute.data_type === 'number' ? 'number' : 'text',
            unit: attribute.unit,
            sort_order: attribute.sort_order,
            filterable: attribute.filterable,
          }
        : {
            label: '',
            key: '',
            data_type: 'text',
            unit: '',
            sort_order: defaultSortRef.current,
            filterable: true,
          },
    );
  }, [open, attribute, form]);

  const handleSubmit = async () => {
    let values: AttributeFormValues;
    try {
      values = await form.validateFields();
    } catch (error: unknown) {
      if (!isFormValidationError(error)) message.error(errorMessage(error));
      return;
    }
    const label = values.label.trim();
    const key = (values.key ?? '').trim();
    const dataType = values.data_type === 'number' ? 'number' : 'text';
    const unit = (values.unit ?? '').trim();
    const sortOrder =
      typeof values.sort_order === 'number' && Number.isFinite(values.sort_order)
        ? Math.trunc(values.sort_order)
        : 0;
    const filterable = Boolean(values.filterable);

    setSaving(true);
    try {
      if (attribute) {
        await settingsApi.updateAttribute(attribute.id, {
          label,
          data_type: dataType,
          unit,
          sort_order: sortOrder,
          filterable,
        });
        message.success('属性已更新');
      } else {
        await settingsApi.createAttribute({
          label,
          key: key === '' ? null : key,
          data_type: dataType,
          unit,
          sort_order: sortOrder,
          filterable,
        });
        message.success('属性已创建');
      }
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ['attributes'] }),
        queryClient.invalidateQueries({ queryKey: ['facets'] }),
        queryClient.invalidateQueries({ queryKey: ['parts'] }),
      ]);
      onClose();
    } catch (error: unknown) {
      message.error(errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Modal
      open={open}
      title={editing ? '编辑属性' : '新增属性'}
      okText="保存"
      cancelText="取消"
      confirmLoading={saving}
      onOk={() => {
        void handleSubmit();
      }}
      onCancel={() => {
        if (!saving) onClose();
      }}
      maskClosable={false}
      forceRender
    >
      <Form form={form} layout="vertical" name="attribute-form">
        <Form.Item
          name="label"
          label="显示名"
          rules={[
            { required: true, whitespace: true, message: '请输入显示名' },
            { max: 100, message: '显示名不超过 100 个字符' },
          ]}
        >
          <Input maxLength={100} placeholder="如：耐压、容差、功率" />
        </Form.Item>

        <Form.Item
          name="key"
          label="键（key）"
          extra={
            editing
              ? '键创建后不可修改。'
              : '可选，只能包含字母、数字和下划线；留空由后端根据显示名自动生成。'
          }
          rules={[
            { max: 64, message: '键不超过 64 个字符' },
            { pattern: /^[A-Za-z0-9_]*$/, message: '只能包含字母、数字和下划线' },
          ]}
        >
          <Input
            maxLength={64}
            placeholder={editing ? '' : '留空自动生成（字母、数字、下划线）'}
            disabled={editing}
          />
        </Form.Item>

        <Row gutter={12}>
          <Col span={12}>
            <Form.Item
              name="data_type"
              label="类型"
              rules={[{ required: true, message: '请选择类型' }]}
            >
              <Select
                options={[
                  { value: 'text', label: '文本' },
                  { value: 'number', label: '数值' },
                ]}
              />
            </Form.Item>
          </Col>
          <Col span={12}>
            <Form.Item name="unit" label="单位">
              <Input maxLength={20} placeholder="如 V、Ω、%、W；可留空" />
            </Form.Item>
          </Col>
        </Row>

        <Row gutter={12}>
          <Col span={12}>
            <Form.Item
              name="sort_order"
              label="排序值"
              extra="数值越小越靠前；留空按 0 保存"
            >
              <InputNumber precision={0} style={{ width: '100%' }} placeholder="如：100" />
            </Form.Item>
          </Col>
          <Col span={12}>
            <Form.Item
              name="filterable"
              label="可筛选"
              valuePropName="checked"
              extra="开启后可在物料库侧栏按该属性筛选"
            >
              <Switch />
            </Form.Item>
          </Col>
        </Row>
      </Form>

      <Alert
        type="info"
        showIcon
        message="修改类型或单位会重算该属性已入库的数值"
        description="已有物料上的属性值文本会保留，但数值型筛选与比较结果会按新类型/单位重新计算。"
      />
    </Modal>
  );
}
