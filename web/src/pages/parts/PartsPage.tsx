import { useMemo, useState } from 'react';
import {
  Alert,
  App,
  Button,
  Empty,
  Input,
  Popconfirm,
  Select,
  Space,
  Table,
  Tag,
  Tooltip,
  Typography,
} from 'antd';
import type { TableColumnsType, TableProps } from 'antd';
import {
  DownOutlined,
  FilterOutlined,
  PlusOutlined,
  ReloadOutlined,
  UpOutlined,
} from '@ant-design/icons';
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import { ApiRequestError, apiDelete, apiGet, errorMessage } from '../../api/client';
import type { FacetsResponse, Part, PartListResponse, Usage } from '../../api/types';
import AttributeFilter, { type AttrCondition } from '../../components/AttributeFilter';
import { serializeAttrConditions } from '../../components/attrFilter';
import PartDrawer from '../../components/PartDrawer';
import PartFormModal from '../../components/PartFormModal';
import { useAttributeDefsQuery, useCategoriesQuery } from '../../components/queries';
import {
  displayAttrValue,
  formatCount,
  formatDateTime,
  partDisplayName,
  projectNamesFromDetails,
  splitAttributeChips,
} from '../../components/partUtils';
import './parts.css';

type PartSort = 'updated_at' | 'value' | 'category' | 'manufacturer' | 'supplier_part' | 'usage_count';
type UsageFilter = 'all' | 'used' | 'unused';

const PART_SORTS: PartSort[] = [
  'updated_at',
  'value',
  'category',
  'manufacturer',
  'supplier_part',
  'usage_count',
];

const USAGE_OPTIONS: Array<{ value: UsageFilter; label: string }> = [
  { value: 'all', label: '全部状态' },
  { value: 'used', label: '已使用' },
  { value: 'unused', label: '未使用' },
];

function isPartSort(value: string): value is PartSort {
  return (PART_SORTS as string[]).includes(value);
}

/** 关键属性 chips：优先展示内置关键属性，其余折叠进 +N 的 Tooltip。 */
function PartAttributeChips({ part, max }: { part: Part; max: number }) {
  const { visible, hidden } = splitAttributeChips(part.attributes ?? [], max);
  if (visible.length === 0) return <span className="muted">—</span>;
  return (
    <div className="parts-attr-cell">
      {visible.map((attr) => (
        <Tooltip key={attr.key} title={`${attr.label}：${displayAttrValue(attr)}`}>
          <span className="attr-chip">
            <b>{attr.label}</b>
            <span>{displayAttrValue(attr)}</span>
          </span>
        </Tooltip>
      ))}
      {hidden.length > 0 && (
        <Tooltip
          title={
            <div>
              {hidden.map((attr) => (
                <div key={attr.key}>
                  {attr.label}：{displayAttrValue(attr)}
                </div>
              ))}
            </div>
          }
        >
          <span className="attr-chip attr-chip-more">+{hidden.length}</span>
        </Tooltip>
      )}
    </div>
  );
}

/** 使用工程：最多展示 2 个工程名，其余以 +N 的 Tooltip 展示全部（含数量与位号）。 */
function PartUsageCell({ usage }: { usage: Usage[] }) {
  const list = usage ?? [];
  if (list.length === 0) return <span className="muted">未使用</span>;
  const visible = list.slice(0, 2);
  const rest = list.slice(2);
  return (
    <div className="parts-usage-cell">
      {visible.map((item) => (
        <Tooltip
          key={item.project_id}
          title={`数量 ${item.qty}${item.designators ? ` · 位号 ${item.designators}` : ''}`}
        >
          <Link
            to={`/projects/${item.project_id}`}
            className="usage-chip usage-chip-link"
            onClick={(event) => event.stopPropagation()}
          >
            {item.project_name}
          </Link>
        </Tooltip>
      ))}
      {rest.length > 0 && (
        <Tooltip
          title={
            <div>
              {list.map((item) => (
                <div key={item.project_id}>
                  {item.project_name}（数量 {item.qty}
                  {item.designators ? `，位号 ${item.designators}` : ''}）
                </div>
              ))}
            </div>
          }
        >
          <span className="usage-chip usage-chip-more">+{rest.length}</span>
        </Tooltip>
      )}
    </div>
  );
}

export default function PartsPage() {
  const { message, modal } = App.useApp();
  const queryClient = useQueryClient();

  // ---- 筛选与分页状态 ----
  const [categoryId, setCategoryId] = useState<number | null>(null);
  const [searchText, setSearchText] = useState('');
  const [q, setQ] = useState('');
  const [manufacturers, setManufacturers] = useState<string[]>([]);
  const [packages, setPackages] = useState<string[]>([]);
  const [projectId, setProjectId] = useState<number | undefined>(undefined);
  const [usage, setUsage] = useState<UsageFilter>('all');
  const [attrConds, setAttrConds] = useState<AttrCondition[]>([]);
  const [filterExpanded, setFilterExpanded] = useState(false);
  const [sort, setSort] = useState<PartSort>('updated_at');
  const [order, setOrder] = useState<'asc' | 'desc'>('desc');
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(50);

  // ---- 弹窗/抽屉状态 ----
  const [formOpen, setFormOpen] = useState(false);
  const [editingPart, setEditingPart] = useState<Part | null>(null);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [drawerPart, setDrawerPart] = useState<Part | null>(null);

  // ---- 查询 ----
  const facetsQuery = useQuery<FacetsResponse>({
    queryKey: ['facets'],
    queryFn: () => apiGet<FacetsResponse>('facets'),
  });
  const categoriesQuery = useCategoriesQuery();
  const attributeDefsQuery = useAttributeDefsQuery();

  const facets = facetsQuery.data;
  const stats = facets?.stats;

  const sortedCategories = useMemo(() => {
    const list = facets?.categories ?? categoriesQuery.data ?? [];
    return [...list].sort((a, b) => a.sort_order - b.sort_order || a.id - b.id);
  }, [facets, categoriesQuery.data]);

  const params = useMemo<Record<string, unknown>>(
    () => ({
      q: q || undefined,
      category_id: categoryId != null ? String(categoryId) : undefined,
      manufacturer: manufacturers.length ? manufacturers.join(',') : undefined,
      package: packages.length ? packages.join(',') : undefined,
      project_id: projectId,
      used: usage === 'used' ? true : undefined,
      unused: usage === 'unused' ? true : undefined,
      attr: serializeAttrConditions(attrConds),
      sort,
      order,
      page,
      page_size: pageSize,
    }),
    [q, categoryId, manufacturers, packages, projectId, usage, attrConds, sort, order, page, pageSize],
  );

  const partsQuery = useQuery<PartListResponse>({
    queryKey: ['parts', params],
    queryFn: () => apiGet<PartListResponse>('parts', params),
    placeholderData: keepPreviousData,
  });

  const manufacturerOptions = useMemo(
    () =>
      (facets?.manufacturers ?? [])
        .filter((item) => item.value !== '')
        .map((item) => ({ value: item.value, label: `${item.value}（${item.count}）` })),
    [facets],
  );

  const packageOptions = useMemo(
    () =>
      (facets?.packages ?? [])
        .filter((item) => item.value !== '')
        .map((item) => ({ value: item.value, label: `${item.value}（${item.count}）` })),
    [facets],
  );

  const projectOptions = useMemo(
    () => (facets?.projects ?? []).map((item) => ({ value: item.id, label: item.name })),
    [facets],
  );

  const invalidateData = () => {
    queryClient.invalidateQueries({ queryKey: ['facets'] });
    queryClient.invalidateQueries({ queryKey: ['parts'] });
    queryClient.invalidateQueries({ queryKey: ['projects'] });
    queryClient.invalidateQueries({ queryKey: ['project'] });
    queryClient.invalidateQueries({ queryKey: ['categories'] });
    queryClient.invalidateQueries({ queryKey: ['attributes'] });
  };

  // ---- 删除物料（409 PART_IN_USE → 二次确认后强制删除）----
  const deleteMutation = useMutation<void, unknown, { part: Part; force: boolean }>({
    mutationFn: ({ part, force }) =>
      apiDelete(`parts/${part.id}`, force ? { force: true } : undefined),
    onSuccess: (_data, vars) => {
      message.success(
        vars.force
          ? `已强制删除物料「${partDisplayName(vars.part)}」`
          : `已删除物料「${partDisplayName(vars.part)}」`,
      );
      queryClient.removeQueries({ queryKey: ['part', vars.part.id] });
      if (drawerPart?.id === vars.part.id) setDrawerOpen(false);
      invalidateData();
    },
    onError: (error, vars) => {
      if (
        !vars.force &&
        error instanceof ApiRequestError &&
        (error.code === 'PART_IN_USE' || error.status === 409)
      ) {
        const names = projectNamesFromDetails(error.details);
        const projectText = names.length > 0 ? names.join('、') : '其他工程';
        modal.confirm({
          title: '该物料正在被工程使用',
          width: 480,
          okText: '强制删除',
          okButtonProps: { danger: true },
          cancelText: '取消',
          content: (
            <div className="delete-confirm-content">
              <p>物料「{partDisplayName(vars.part)}」被以下工程使用：</p>
              <p className="delete-confirm-projects">{projectText}</p>
              <p>强制删除后，这些工程中关联的 BOM 行也会被一并移除，且不可恢复。仍要删除吗？</p>
            </div>
          ),
          onOk: async () => {
            try {
              await deleteMutation.mutateAsync({ part: vars.part, force: true });
            } catch {
              // 错误消息已在 onError 中提示
            }
          },
        });
        return;
      }
      message.error(errorMessage(error));
    },
  });

  // ---- 交互 ----
  const openCreateForm = () => {
    setEditingPart(null);
    setFormOpen(true);
  };

  const openEditForm = (part: Part) => {
    setEditingPart(part);
    setFormOpen(true);
  };

  const openDrawer = (part: Part) => {
    setDrawerPart(part);
    setDrawerOpen(true);
  };

  const handleSaved = (saved: Part, reused: boolean) => {
    const wasEditing = editingPart != null;
    setFormOpen(false);
    if (reused) {
      message.info('已复用已有物料');
      setDrawerPart(saved);
      setDrawerOpen(true);
      return;
    }
    message.success(wasEditing ? '物料已更新' : '物料已创建');
    if (drawerOpen) setDrawerPart(saved);
  };

  const selectCategory = (nextId: number | null) => {
    setCategoryId(nextId);
    setPage(1);
  };

  const resetFilters = () => {
    setCategoryId(null);
    setSearchText('');
    setQ('');
    setManufacturers([]);
    setPackages([]);
    setProjectId(undefined);
    setUsage('all');
    setAttrConds([]);
    setFilterExpanded(false);
    setPage(1);
  };

  const handleTableChange: TableProps<Part>['onChange'] = (pagination, _filters, sorter, extra) => {
    if (extra.action === 'paginate') {
      const nextSize = pagination.pageSize ?? pageSize;
      if (nextSize !== pageSize) {
        setPageSize(nextSize);
        setPage(1);
      } else {
        setPage(pagination.current ?? 1);
      }
      return;
    }
    if (extra.action === 'sort') {
      const single = Array.isArray(sorter) ? sorter[0] : sorter;
      const key = typeof single?.columnKey === 'string' ? single.columnKey : '';
      if (single?.order && isPartSort(key)) {
        setSort(key);
        setOrder(single.order === 'ascend' ? 'asc' : 'desc');
      } else {
        setSort('updated_at');
        setOrder('desc');
      }
      setPage(1);
    }
  };

  const attrCount = attrConds.length;
  const rows = partsQuery.data?.items ?? [];
  const total = partsQuery.data?.total ?? 0;
  const statValue = (value: number | undefined) => (value == null ? '–' : formatCount(value));

  // ---- 表格列 ----
  const columns: TableColumnsType<Part> = [
    {
      title: '物料',
      key: 'value',
      dataIndex: 'value',
      width: 200,
      sorter: true,
      sortOrder: sort === 'value' ? (order === 'asc' ? 'ascend' : 'descend') : null,
      render: (_value: string, record: Part) => (
        <div className="part-cell">
          <div
            className="part-cell-value clickable"
            onClick={(event) => {
              event.stopPropagation();
              openDrawer(record);
            }}
            title="查看物料详情"
          >
            {record.value || '（无型号）'}
          </div>
          {record.description && (
            <div className="part-cell-desc" title={record.description}>
              {record.description}
            </div>
          )}
        </div>
      ),
    },
    {
      title: '分类',
      key: 'category_name',
      dataIndex: 'category_name',
      width: 90,
      render: (value: string) => (value ? <Tag>{value}</Tag> : <span className="muted">—</span>),
    },
    {
      title: '封装',
      key: 'package',
      dataIndex: 'package',
      width: 100,
      render: (value: string) =>
        value ? (
          <Tooltip title={value}>
            <span className="cell-ellipsis">{value}</span>
          </Tooltip>
        ) : (
          <span className="muted">—</span>
        ),
    },
    {
      title: '品牌 / 厂家',
      key: 'manufacturer',
      dataIndex: 'manufacturer',
      width: 110,
      render: (value: string) =>
        value ? (
          <Tooltip title={value}>
            <span className="cell-ellipsis">{value}</span>
          </Tooltip>
        ) : (
          <span className="muted">—</span>
        ),
    },
    {
      title: '厂家型号',
      key: 'mpn',
      dataIndex: 'mpn',
      width: 130,
      ellipsis: { showTitle: false },
      render: (value: string) =>
        value ? (
          <Tooltip title={value}>
            <span>{value}</span>
          </Tooltip>
        ) : (
          <span className="muted">—</span>
        ),
    },
    {
      title: '立创料号',
      key: 'supplier_part',
      dataIndex: 'supplier_part',
      width: 120,
      render: (value: string) =>
        value ? (
          <span onClick={(event) => event.stopPropagation()}>
            <Typography.Text
              code
              copyable={{ text: value, tooltips: ['复制料号', '已复制'] }}
              className="part-number"
            >
              {value}
            </Typography.Text>
          </span>
        ) : (
          <span className="muted">—</span>
        ),
    },
    {
      title: '关键属性',
      key: 'attributes',
      width: 240,
      render: (_value: unknown, record: Part) => <PartAttributeChips part={record} max={4} />,
    },
    {
      title: '使用工程',
      key: 'usage_count',
      width: 150,
      sorter: true,
      sortOrder: sort === 'usage_count' ? (order === 'asc' ? 'ascend' : 'descend') : null,
      render: (_value: unknown, record: Part) => <PartUsageCell usage={record.usage ?? []} />,
    },
    {
      title: '操作',
      key: 'actions',
      width: 130,
      fixed: 'right',
      render: (_value: unknown, record: Part) => (
        <div className="parts-row-actions" onClick={(event) => event.stopPropagation()}>
          <Button type="link" size="small" onClick={() => openDrawer(record)}>
            详情
          </Button>
          <Button type="link" size="small" onClick={() => openEditForm(record)}>
            编辑
          </Button>
          <Popconfirm
            title="删除物料"
            description={`确定删除「${partDisplayName(record)}」吗？被工程使用的物料需再次确认后强制删除。`}
            okText="删除"
            cancelText="取消"
            okButtonProps={{ danger: true }}
            onConfirm={async () => {
              try {
                await deleteMutation.mutateAsync({ part: record, force: false });
              } catch {
                // 冲突确认或错误提示由 onError 处理
              }
            }}
          >
            <Button type="link" size="small" danger>
              删除
            </Button>
          </Popconfirm>
        </div>
      ),
    },
  ];

  return (
    <div>
      <div className="page-head">
        <div>
          <Typography.Title level={3} className="page-title">
            物料库
          </Typography.Title>
          <div className="page-subtitle">
            统一管理元器件物料与关键属性；物料可在多个工程 BOM 间复用，未使用物料可安全清理。
          </div>
        </div>
        <Space wrap>
          <Button type="primary" icon={<PlusOutlined />} onClick={openCreateForm}>
            新增物料
          </Button>
        </Space>
      </div>

      <div className="stat-grid">
        <div className="stat-card">
          <div className="stat-label">物料总数</div>
          <div className="stat-value">{statValue(stats?.parts)}</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">工程数</div>
          <div className="stat-value">{statValue(stats?.projects)}</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">已用物料</div>
          <div className="stat-value">{statValue(stats?.used_parts)}</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">未用物料</div>
          <div className="stat-value">{statValue(stats?.unused_parts)}</div>
        </div>
      </div>

      {facetsQuery.isError && (
        <Alert
          type="error"
          showIcon
          style={{ marginBottom: 12 }}
          message="筛选项加载失败"
          description={errorMessage(facetsQuery.error)}
          action={
            <Button size="small" onClick={() => facetsQuery.refetch()}>
              重试
            </Button>
          }
        />
      )}

      <div className="parts-layout">
        <aside className="panel parts-sidebar">
          <div className="parts-sidebar-title">物料分类</div>
          <div className="cat-list">
            <button
              type="button"
              className={`cat-item${categoryId == null ? ' is-active' : ''}`}
              onClick={() => selectCategory(null)}
            >
              <span className="cat-item-name">全部物料</span>
              <span className="cat-count">{statValue(stats?.parts)}</span>
            </button>
            {sortedCategories.map((category) => (
              <button
                key={category.id}
                type="button"
                className={`cat-item${categoryId === category.id ? ' is-active' : ''}`}
                onClick={() => selectCategory(category.id)}
                title={category.name}
              >
                <span className="cat-item-name">{category.name}</span>
                <span className="cat-count">{formatCount(category.part_count)}</span>
              </button>
            ))}
          </div>
        </aside>

        <div className="parts-main">
          <div className="panel parts-filter-panel">
            <div className="parts-filter-row">
              <Input.Search
                allowClear
                value={searchText}
                placeholder="搜索型号 / MPN / 立创料号 / 描述…"
                style={{ width: 270 }}
                onChange={(event) => {
                  const next = event.target.value;
                  setSearchText(next);
                  if (next === '' && q !== '') {
                    setQ('');
                    setPage(1);
                  }
                }}
                onSearch={(value) => {
                  setSearchText(value);
                  setQ(value.trim());
                  setPage(1);
                }}
              />
              <Select
                mode="multiple"
                allowClear
                showSearch
                optionFilterProp="label"
                maxTagCount="responsive"
                placeholder="品牌 / 厂家"
                value={manufacturers}
                options={manufacturerOptions}
                style={{ minWidth: 170, flex: '0 1 210px' }}
                onChange={(values: string[]) => {
                  setManufacturers(values);
                  setPage(1);
                }}
              />
              <Select
                mode="multiple"
                allowClear
                showSearch
                optionFilterProp="label"
                maxTagCount="responsive"
                placeholder="封装"
                value={packages}
                options={packageOptions}
                style={{ minWidth: 140, flex: '0 1 170px' }}
                onChange={(values: string[]) => {
                  setPackages(values);
                  setPage(1);
                }}
              />
              <Select
                allowClear
                showSearch
                optionFilterProp="label"
                placeholder="使用工程"
                value={projectId}
                options={projectOptions}
                style={{ width: 160 }}
                onChange={(value: number | undefined) => {
                  setProjectId(value ?? undefined);
                  setPage(1);
                }}
              />
              <Select
                value={usage}
                options={USAGE_OPTIONS}
                style={{ width: 116 }}
                onChange={(value: UsageFilter) => {
                  setUsage(value);
                  setPage(1);
                }}
              />
              <Button
                type={filterExpanded || attrCount > 0 ? 'primary' : 'default'}
                icon={<FilterOutlined />}
                onClick={() => setFilterExpanded((prev) => !prev)}
              >
                属性筛选{attrCount > 0 ? `（${attrCount}）` : ''}
                {filterExpanded ? <UpOutlined /> : <DownOutlined />}
              </Button>
              <Button icon={<ReloadOutlined />} onClick={resetFilters}>
                重置
              </Button>
            </div>
            {(filterExpanded || attrCount > 0) && (
              <div className="parts-filter-extra">
                <AttributeFilter
                  facets={facets?.attributes ?? []}
                  value={attrConds}
                  onChange={(next) => {
                    setAttrConds(next);
                    setPage(1);
                  }}
                  compact
                />
              </div>
            )}
          </div>

          {partsQuery.isError && (
            <Alert
              type="error"
              showIcon
              message="物料列表加载失败"
              description={errorMessage(partsQuery.error)}
              action={
                <Button size="small" onClick={() => partsQuery.refetch()}>
                  重试
                </Button>
              }
            />
          )}

          <div className="parts-table-panel">
            <div className="parts-table-head">
              <span className="parts-table-title">物料列表</span>
              <span className="muted">
                共 {formatCount(total)} 条
                {categoryId != null && (
                  <>
                    {' · '}分类：
                    {sortedCategories.find((item) => item.id === categoryId)?.name ?? categoryId}
                  </>
                )}
              </span>
            </div>
            <Table<Part>
              className="parts-table"
              rowKey="id"
              size="middle"
              columns={columns}
              dataSource={rows}
              loading={partsQuery.isFetching}
              scroll={{ x: 1280 }}
              onChange={handleTableChange}
              onRow={(record) => ({
                onClick: () => openDrawer(record),
                style: { cursor: 'pointer' },
              })}
              locale={{
                emptyText: partsQuery.isLoading ? (
                  <span className="muted">加载中…</span>
                ) : (
                  <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="没有符合条件的物料">
                    <Space wrap>
                      <Button type="primary" onClick={openCreateForm}>
                        新增物料
                      </Button>
                      <Button onClick={resetFilters}>重置筛选</Button>
                    </Space>
                  </Empty>
                ),
              }}
              pagination={{
                current: page,
                pageSize,
                total,
                showSizeChanger: true,
                pageSizeOptions: [20, 50, 100],
                showTotal: (count) => `共 ${formatCount(count)} 条`,
              }}
            />
          </div>
        </div>
      </div>

      <PartDrawer
        open={drawerOpen}
        part={drawerPart}
        attributeDefs={attributeDefsQuery.data}
        onClose={() => setDrawerOpen(false)}
        onEdit={openEditForm}
      />
      <PartFormModal
        open={formOpen}
        part={editingPart}
        categories={sortedCategories}
        attributeDefs={attributeDefsQuery.data ?? []}
        onCancel={() => setFormOpen(false)}
        onSaved={handleSaved}
      />
    </div>
  );
}
