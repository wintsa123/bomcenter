import { useMemo, useState } from 'react';
import {
  Alert,
  App as AntApp,
  Button,
  Popconfirm,
  Space,
  Table,
  Tag,
  Typography,
} from 'antd';
import type { TableColumnsType } from 'antd';
import { DeleteOutlined, EditOutlined, PlusOutlined } from '@ant-design/icons';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { errorMessage } from '../../api/client';
import type { AttributeDef } from '../../api/types';
import AttributeFormModal from './AttributeFormModal';
import { settingsApi } from './settingsApi';

const { Text } = Typography;

function dataTypeTag(dataType: string) {
  return dataType === 'number' ? <Tag color="blue">数值</Tag> : <Tag>文本</Tag>;
}

export default function AttributesPanel() {
  const { message } = AntApp.useApp();
  const queryClient = useQueryClient();
  const [formOpen, setFormOpen] = useState(false);
  const [editing, setEditing] = useState<AttributeDef | null>(null);

  const attributesQuery = useQuery<AttributeDef[]>({
    queryKey: ['attributes'],
    queryFn: settingsApi.listAttributes,
  });
  const attributes = attributesQuery.data ?? [];

  const nextSortOrder = useMemo(() => {
    const max = attributes.reduce(
      (acc, attribute) => Math.max(acc, attribute.sort_order),
      0,
    );
    return max + 10;
  }, [attributes]);

  const openCreate = () => {
    setEditing(null);
    setFormOpen(true);
  };

  const openEdit = (attribute: AttributeDef) => {
    setEditing(attribute);
    setFormOpen(true);
  };

  const closeForm = () => {
    setFormOpen(false);
    setEditing(null);
  };

  const handleDelete = async (attribute: AttributeDef) => {
    try {
      await settingsApi.deleteAttribute(attribute.id);
      message.success(`属性「${attribute.label}」已删除`);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ['attributes'] }),
        queryClient.invalidateQueries({ queryKey: ['facets'] }),
        queryClient.invalidateQueries({ queryKey: ['parts'] }),
      ]);
    } catch (error: unknown) {
      message.error(errorMessage(error));
    }
  };

  const columns: TableColumnsType<AttributeDef> = [
    {
      title: '显示名',
      dataIndex: 'label',
      key: 'label',
      render: (label: string) => <Text strong>{label}</Text>,
    },
    {
      title: '键（key）',
      dataIndex: 'key',
      key: 'key',
      width: 180,
      render: (key: string) => (
        <Text code className="settings-key">
          {key}
        </Text>
      ),
    },
    {
      title: '类型',
      dataIndex: 'data_type',
      key: 'data_type',
      width: 90,
      render: (dataType: string) => dataTypeTag(dataType),
    },
    {
      title: '单位',
      dataIndex: 'unit',
      key: 'unit',
      width: 80,
      render: (unit: string) => (unit ? unit : <span className="muted">—</span>),
    },
    {
      title: '排序',
      dataIndex: 'sort_order',
      key: 'sort_order',
      width: 80,
      align: 'right',
    },
    {
      title: '可筛选',
      dataIndex: 'filterable',
      key: 'filterable',
      width: 90,
      render: (filterable: boolean) =>
        filterable ? <Tag color="green">是</Tag> : <Tag>否</Tag>,
    },
    {
      title: '引用物料数',
      dataIndex: 'part_count',
      key: 'part_count',
      width: 110,
      align: 'right',
      render: (count: number) => (count > 0 ? count : <span className="muted">0</span>),
    },
    {
      title: '操作',
      key: 'actions',
      width: 160,
      fixed: 'right',
      render: (_value: unknown, record: AttributeDef) => (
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
            title={`删除属性「${record.label}」？`}
            description="将删除所有物料上的该属性值，且不可恢复。"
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
          属性定义用于记录物料参数（如耐压、容差、功率等）。修改类型或单位会重算该属性已入库的数值；删除属性会同时删除所有物料上的该属性值。
        </div>
        <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
          新增属性
        </Button>
      </div>

      {attributesQuery.isError && (
        <Alert
          style={{ marginBottom: 12 }}
          type="error"
          showIcon
          message="属性列表加载失败"
          description={errorMessage(attributesQuery.error)}
          action={
            <Button size="small" onClick={() => void attributesQuery.refetch()}>
              重试
            </Button>
          }
        />
      )}

      <Table<AttributeDef>
        rowKey="id"
        size="middle"
        loading={attributesQuery.isLoading}
        columns={columns}
        dataSource={attributes}
        pagination={false}
        scroll={{ x: 960 }}
        locale={{
          emptyText: attributesQuery.isLoading
            ? '加载中…'
            : '还没有属性定义，点击右上角“新增属性”创建。',
        }}
      />

      <AttributeFormModal
        open={formOpen}
        attribute={editing}
        defaultSortOrder={nextSortOrder}
        onClose={closeForm}
      />
    </div>
  );
}
