import { useEffect, useState } from 'react';
import { Alert, Button, Form, Input, Modal } from 'antd';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { apiPatch, apiPost, errorMessage } from '../api/client';
import type { ProjectSummary } from '../api/types';

export interface ProjectFormModalProps {
  open: boolean;
  /** 传入表示编辑（重命名/改描述），不传表示新建工程。 */
  project?: Pick<ProjectSummary, 'id' | 'name' | 'description'> | null;
  onCancel: () => void;
  onSaved: (project: ProjectSummary) => void;
}

interface ProjectFormValues {
  name?: string;
  description?: string;
}

/** 新建工程 / 编辑工程信息（名称 + 描述）弹窗。 */
export default function ProjectFormModal({ open, project, onCancel, onSaved }: ProjectFormModalProps) {
  const [form] = Form.useForm<ProjectFormValues>();
  const [submitError, setSubmitError] = useState<string | null>(null);
  const queryClient = useQueryClient();

  const projectId = project?.id ?? null;
  const isEdit = projectId != null;

  useEffect(() => {
    if (!open) return;
    setSubmitError(null);
    form.setFieldsValue({
      name: project?.name ?? '',
      description: project?.description ?? '',
    });
    // project 为打开时的快照，仅依赖 open 与工程 id
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, projectId]);

  const mutation = useMutation<ProjectSummary, unknown, { name: string; description: string }>({
    mutationFn: (payload) =>
      isEdit
        ? apiPatch<ProjectSummary>(`projects/${projectId}`, payload)
        : apiPost<ProjectSummary>('projects', payload),
    onSuccess: (saved) => {
      queryClient.invalidateQueries({ queryKey: ['projects'] });
      queryClient.invalidateQueries({ queryKey: ['facets'] });
      if (isEdit) queryClient.invalidateQueries({ queryKey: ['project', projectId] });
      onSaved(saved);
    },
    onError: (error) => {
      setSubmitError(errorMessage(error));
    },
  });

  const handleCancel = () => {
    if (!mutation.isPending) onCancel();
  };

  const handleFinish = (values: ProjectFormValues) => {
    setSubmitError(null);
    const name = (values.name ?? '').trim();
    const description = (values.description ?? '').trim();
    if (!name) {
      form.setFields([{ name: 'name', errors: ['请输入工程名称'] }]);
      return;
    }
    mutation.mutate({ name, description });
  };

  return (
    <Modal
      open={open}
      title={isEdit ? '编辑工程' : '新建工程'}
      width={520}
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
          {isEdit ? '保存' : '创建'}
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
          label="工程名称"
          name="name"
          rules={[
            { required: true, whitespace: true, message: '请输入工程名称' },
            { max: 100, message: '工程名称不能超过 100 个字符' },
          ]}
        >
          <Input placeholder="如：主板 V1.0" maxLength={100} showCount />
        </Form.Item>
        <Form.Item label="描述" name="description">
          <Input.TextArea rows={3} placeholder="可选，如版本、适用产品等说明" />
        </Form.Item>
      </Form>
    </Modal>
  );
}
