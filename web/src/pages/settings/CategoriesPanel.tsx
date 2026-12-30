import { useMemo, useState } from 'react';
import {
  Alert,
  App as AntApp,
  Button,
  Popconfirm,
  Space,
  Table,
  Typography,
} from 'antd';
import type { TableColumnsType } from 'antd';
import { DeleteOutlined, EditOutlined, PlusOutlined } from '@ant-design/icons';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { errorMessage } from '../../api/client';
import type { Category } from '../../api/types';
import CategoryFormModal from './CategoryFormModal';
import { settingsApi } from './settingsApi';

const { Text } = Typography;

export default function CategoriesPanel() {
  const { message } = AntApp.useApp();
  const queryClient = useQueryClient();
  const [formOpen, setFormOpen] = useState(false);
  const [editing, setEditing] = useState<Category | null>(null);

  const categoriesQuery = useQuery<Category[]>({
    queryKey: ['categories'],
    queryFn: settingsApi.listCategories,
  });
  const categories = categoriesQuery.data ?? [];

  const nextSortOrder = useMemo(() => {
    const max = categories.reduce(
      (acc, category) => Math.max(acc, category.sort_order),
      0,
    );
    return max + 10;
  }, [categories]);

  const openCreate = () => {
    setEditing(null);
    setFormOpen(true);
  };

  const openEdit = (category: Category) => {
    setEditing(category);
    setFormOpen(true);
  };

  const closeForm = () => {
    setFormOpen(false);
    setEditing(null);
  };

  const handleDelete = async (category: Category) => {
    try {
      await settingsApi.deleteCategory(category.id);
      message.success(`分类「${category.name}」已删除`);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ['categories'] }),
        queryClient.invalidateQueries({ queryKey: ['facets'] }),
      ]);
    } catch (error: unknown) {
      // 包括 409 CATEGORY_IN_USE：直接展示后端提示（分类下仍有物料，需先清空/迁移）。
      message.error(errorMessage(error));
    }
  };

  const columns: TableColumnsType<Category> = [
    {
      title: '名称',
      dataIndex: 'name',
      key: 'name',
      render: (name: string) => <Text strong>{name}</Text>,
    },
    {
      title: '排序值',
      dataIndex: 'sort_order',
      key: 'sort_order',
      width: 110,
      align: 'right',
    },
    {
      title: '物料数',
      dataIndex: 'part_count',
      key: 'part_count',
      width: 110,
      align: 'right',
      render: (count: number) =>
        count > 0 ? count : <span className="muted">0</span>,
    },
    {
      title: '操作',
      key: 'actions',
      width: 160,
      fixed: 'right',
      render: (_value: unknown, record: Category) => (
        <Space size={4}>
          <Button
            type="link"
            size="small"
            icon={<EditOutlined />}
            onClick={() => openEdit(record)}
          >
            编辑
          </Button>
          <Popconfirm
            title={`删除分类「${record.name}」？`}
            description="删除前需先清空或迁移该分类下的物料；仍有物料时无法删除。"
            okText="删除"
            cancelText="取消"
            okButtonProps={{ danger: true }}
            onConfirm={() => handleDelete(record)}
          >
            <Button type="link" size="small" danger icon={<DeleteOutlined />}>
              删除
            </Button>
          </Popconfirm>
        </Space>
      ),
    },
  ];

  return (
    <div className="settings-panel-inner">
      <div className="settings-panel-head">
        <div className="settings-panel-desc">
          分类用于物料库侧栏筛选与 BOM 分组。删除分类前需先清空或迁移该分类下的物料，否则会被拒绝（仍有物料时无法删除）。
        </div>
        <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
          新增分类
        </Button>
      </div>

      {categoriesQuery.isError && (
        <Alert
          style={{ marginBottom: 12 }}
          type="error"
          showIcon
          message="分类列表加载失败"
          description={errorMessage(categoriesQuery.error)}
          action={
            <Button size="small" onClick={() => void categoriesQuery.refetch()}>
              重试
            </Button>
          }
        />
      )}

      <Table<Category>
        rowKey="id"
        size="middle"
        loading={categoriesQuery.isLoading}
        columns={columns}
        dataSource={categories}
        pagination={false}
        scroll={{ x: 640 }}
        locale={{
          emptyText: categoriesQuery.isLoading
            ? '加载中…'
            : '还没有分类，点击右上角“新增分类”创建。',
        }}
      />

      <CategoryFormModal
        open={formOpen}
        category={editing}
        defaultSortOrder={nextSortOrder}
        onClose={closeForm}
      />
    </div>
  );
}
