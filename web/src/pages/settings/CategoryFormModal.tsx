import { useEffect, useRef, useState } from 'react';
import { App as AntApp, Form, Input, InputNumber, Modal } from 'antd';
import { useQueryClient } from '@tanstack/react-query';
import { errorMessage } from '../../api/client';
import type { Category } from '../../api/types';
import { isFormValidationError, settingsApi } from './settingsApi';

interface CategoryFormValues {
  name: string;
  sort_order: number | null;
}

export interface CategoryFormModalProps {
  open: boolean;
  /** null 表示新增，否则为编辑。 */
  category: Category | null;
  /** 新增时的默认排序值（已有最大排序值 + 10）。 */
  defaultSortOrder: number;
  onClose: () => void;
}

export default function CategoryFormModal({
  open,
  category,
  defaultSortOrder,
  onClose,
}: CategoryFormModalProps) {
  const { message } = AntApp.useApp();
  const queryClient = useQueryClient();
  const [form] = Form.useForm<CategoryFormValues>();
  const [saving, setSaving] = useState(false);
  const editing = category !== null;
  const defaultSortRef = useRef(defaultSortOrder);
  defaultSortRef.current = defaultSortOrder;

  useEffect(() => {
    if (!open) return;
    setSaving(false);
    form.resetFields();
    form.setFieldsValue(
      category
        ? { name: category.name, sort_order: category.sort_order }
        : { name: '', sort_order: defaultSortRef.current },
    );
  }, [open, category, form]);

  const handleSubmit = async () => {
    let values: CategoryFormValues;
    try {
      values = await form.validateFields();
    } catch (error: unknown) {
      // 表单校验失败：字段下方已显示错误，无需全局提示。
      if (!isFormValidationError(error)) message.error(errorMessage(error));
      return;
    }
    const name = values.name.trim();
    const sortOrder =
      typeof values.sort_order === 'number' && Number.isFinite(values.sort_order)
        ? Math.trunc(values.sort_order)
        : 0;
    setSaving(true);
    try {
      if (category) {
        await settingsApi.updateCategory(category.id, { name, sort_order: sortOrder });
        message.success('分类已更新');
      } else {
        await settingsApi.createCategory({ name, sort_order: sortOrder });
        message.success('分类已创建');
      }
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ['categories'] }),
        queryClient.invalidateQueries({ queryKey: ['facets'] }),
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
      title={editing ? '编辑分类' : '新增分类'}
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
      <Form form={form} layout="vertical" name="category-form">
        <Form.Item
          name="name"
          label="分类名称"
          rules={[
            { required: true, whitespace: true, message: '请输入分类名称' },
            { max: 100, message: '分类名称不超过 100 个字符' },
          ]}
        >
          <Input maxLength={100} placeholder="如：电阻、电容、连接器" />
        </Form.Item>
        <Form.Item
          name="sort_order"
          label="排序值"
          extra="数值越小越靠前；留空按 0 保存"
        >
          <InputNumber precision={0} style={{ width: '100%' }} placeholder="如：100" />
        </Form.Item>
      </Form>
    </Modal>
  );
}
