import { useEffect, useMemo, useState } from 'react';
import {
  Alert,
  App,
  Button,
  Checkbox,
  Dropdown,
  Empty,
  Input,
  Pagination,
  Popconfirm,
  Select,
  Skeleton,
  Space,
  Spin,
  Tag,
  Tooltip,
  Typography,
} from 'antd';
import {
  CloudUploadOutlined,
  DeleteOutlined,
  EditOutlined,
  EyeOutlined,
  FilterOutlined,
  PlusOutlined,
  ReloadOutlined,
  SortAscendingOutlined,
  SortDescendingOutlined,
  SwapOutlined,
} from '@ant-design/icons';
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ApiRequestError, apiDelete, apiGet, apiPost, errorMessage } from '../../api/client';
import type { FacetsResponse, Part, PartListResponse, ProjectRef } from '../../api/types';
import AttributeFilter, { type AttrCondition } from '../../components/AttributeFilter';
import { serializeAttrConditions } from '../../components/attrFilter';
import PartDrawer from '../../components/PartDrawer';
import PartFormModal from '../../components/PartFormModal';
import PartThumb from '../../components/PartThumb';
import StockAdjustModal from '../../components/StockAdjustModal';
import { useAttributeDefsQuery, useCategoriesQuery } from '../../components/queries';
import ImportModal from '../../components/import/ImportModal';
import ProjectLibraryImport from '../../components/ProjectLibraryImport';
import {
  categoryTagColor,
  formatCount,
  partDisplayName,
  projectNamesFromDetails,
  stockStatus,
  stockStatusLabel,
} from '../../components/partUtils';
import './parts.css';

type PartSort = 'updated_at' | 'stock' | 'value' | 'usage_count';

const PART_SORTS: PartSort[] = ['updated_at', 'stock', 'value', 'usage_count'];

const SORT_OPTIONS: Array<{ value: PartSort; label: string }> = [
  { value: 'updated_at', label: '更新时间' },
  { value: 'stock', label: '现有库存' },
  { value: 'value', label: '数值 / 型号' },
  { value: 'usage_count', label: '使用工程数' },
];

const PAGE_SIZES: number[] = [20, 40, 80];
const DEFAULT_PAGE_SIZE = 20;

function isPartSort(value: string): value is PartSort {
  return (PART_SORTS as string[]).includes(value);
}

// ---------------------------------------------------------------------------
// 卡片内的子组件
// ---------------------------------------------------------------------------

interface PartCardProps {
  selected: boolean;
  projects: ProjectRef[];
  onSelect: (selected: boolean) => void;
  part: Part;
  onOpen: (part: Part) => void;
  onEdit: (part: Part) => void;
  onAdjust: (part: Part) => void;
  onDelete: (part: Part) => Promise<void> | void;
}

/** 物料卡片（紧凑版，参考立创商城）：图片 + 型号 + 厂家·封装 + 料号 + 库存 + 图标操作。 */
function PartCard({ selected, projects, onSelect, part, onOpen, onEdit, onAdjust, onDelete }: PartCardProps) {
  const status = stockStatus(part);
  const voltage = part.attributes.find(a => a.key === 'voltage_rating')?.value_text;
  const title = part.value || part.mpn || part.supplier_part || '（无型号）';
  const metaLine = [part.package, voltage, part.manufacturer]
    .map((item) => (item ?? '').trim())
    .filter((item) => item !== '')
    .join(' · ');
  const codeLine = [
    part.mpn ? `MPN ${part.mpn}` : '',
    part.supplier_part ? `立创料号 ${part.supplier_part}` : '',
  ]
    .filter((item) => item !== '')
    .join(' · ');
  return (
    <article className={`part-card${selected ? ' is-selected' : ''}`} onClick={() => onOpen(part)}>
      <Checkbox className="part-select" checked={selected} aria-label={`选择 ${title}`}
        onClick={event => event.stopPropagation()} onChange={e => onSelect(e.target.checked)} />
      <div className="part-card-thumb-wrap">
        <PartThumb partId={part.id} alt={part.mpn || title} className="part-card-thumb" />
        <Tag
          color={categoryTagColor(part.category_name)}
          className="part-card-cat"
          title={part.category_name || '未分类'}
        >
          {part.category_name || '未分类'}
        </Tag>
      </div>

      <div className="part-card-body">
        <div className="part-card-title" title={part.value || title}>
          {title}
        </div>
        <div className="part-card-meta" title={metaLine || undefined}>
          {metaLine || '—'}
        </div>
        {codeLine ? (
          <div className="part-card-code" title={codeLine}>
            {codeLine}
          </div>
        ) : null}

        <div className="part-card-stockline">
          {projects.length > 0 && (
            <Tooltip title={projects.map(p => (
              <div key={p.id}>{p.name} · {part.usage.some(u => u.project_id === p.id) ? '工程引用' : '数值、耐压匹配'}</div>
            ))}>
              <span className="part-projects">
                <span>{projects[0].name}</span>
                {projects.length > 1 && <b>+{projects.length - 1}</b>}
              </span>
            </Tooltip>
          )}
          <span className={`part-card-available is-${status}`} title={stockStatusLabel(status)}>
            库存 {formatCount(part.stock_qty)}
          </span>
        </div>

      </div>
      <footer className="part-card-actions" onClick={(event) => event.stopPropagation()}>
          <Tooltip title="查看详情">
            <Button
              type="text"
              size="small"
              icon={<EyeOutlined />}
              onClick={() => onOpen(part)}
              aria-label={`查看 ${partDisplayName(part)} 详情`}
            />
          </Tooltip>
          <Tooltip title="编辑物料">
            <Button
              type="text"
              size="small"
              icon={<EditOutlined />}
              onClick={() => onEdit(part)}
              aria-label={`编辑 ${partDisplayName(part)}`}
            />
          </Tooltip>
          <Tooltip title="调整库存">
            <Button
              type="text"
              size="small"
              icon={<SwapOutlined />}
              onClick={() => onAdjust(part)}
              aria-label={`调整 ${partDisplayName(part)} 库存`}
            />
          </Tooltip>
          <Tooltip title="删除物料">
            <Popconfirm
              title="删除物料"
              description={`确定删除「${partDisplayName(part)}」吗？被工程使用的物料需再次确认后强制删除。`}
              okText="删除"
              cancelText="取消"
              okButtonProps={{ danger: true }}
              onConfirm={() => onDelete(part)}
            >
              <Button
                type="text"
                size="small"
                danger
                icon={<DeleteOutlined />}
                aria-label={`删除 ${partDisplayName(part)}`}
              />
            </Popconfirm>
          </Tooltip>
      </footer>
    </article>
  );
}

// ---------------------------------------------------------------------------
// 页面
// ---------------------------------------------------------------------------

export default function PartsPage() {
  const { message, modal } = App.useApp();
  const queryClient = useQueryClient();
  const [source, setSource] = useState<string>();

  // ---- 筛选与分页状态 ----
  const [categoryId, setCategoryId] = useState<number | null>(null);
  const [searchText, setSearchText] = useState('');
  const [q, setQ] = useState('');
  const [manufacturers, setManufacturers] = useState<string[]>([]);
  const [packages, setPackages] = useState<string[]>([]);
  const [projectId, setProjectId] = useState<number | undefined>(undefined);
  const [attrConds, setAttrConds] = useState<AttrCondition[]>([]);
  const [filterExpanded, setFilterExpanded] = useState(false);
  const [sort, setSort] = useState<PartSort>('updated_at');
  const [order, setOrder] = useState<'asc' | 'desc'>('desc');
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState<number>(DEFAULT_PAGE_SIZE);

  // ---- 弹窗/抽屉状态 ----
  const [formOpen, setFormOpen] = useState(false);
  const [editingPart, setEditingPart] = useState<Part | null>(null);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [drawerPart, setDrawerPart] = useState<Part | null>(null);
  const [adjustOpen, setAdjustOpen] = useState(false);
  const [adjustPart, setAdjustPart] = useState<Part | null>(null);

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
      include_unavailable: true,
      attr: serializeAttrConditions(attrConds),
      sort,
      order,
      page,
      page_size: pageSize,
    }),
    [
      q,
      categoryId,
      manufacturers,
      packages,
      projectId,
      attrConds,
      sort,
      order,
      page,
      pageSize,
    ],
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

  // 搜索框防抖：输入停止 350ms 后提交（回车 / 点击搜索按钮会立即提交）
  useEffect(() => {
    const next = searchText.trim();
    if (next === q) return undefined;
    const timer = window.setTimeout(() => {
      setQ(next);
      setPage(1);
    }, 350);
    return () => window.clearTimeout(timer);
  }, [searchText, q]);

  // 页码越界（例如删除/筛选后总数变少）时回到第 1 页
  useEffect(() => {
    const data = partsQuery.data;
    if (!data || partsQuery.isFetching) return;
    if (data.total > 0 && data.items.length === 0 && page > 1) setPage(1);
  }, [partsQuery.data, partsQuery.isFetching, page]);

  const invalidateData = () => {
    queryClient.invalidateQueries({ queryKey: ['facets'] });
    queryClient.invalidateQueries({ queryKey: ['parts'] });
    queryClient.invalidateQueries({ queryKey: ['projects'] });
    queryClient.invalidateQueries({ queryKey: ['project'] });
    queryClient.invalidateQueries({ queryKey: ['categories'] });
    queryClient.invalidateQueries({ queryKey: ['attributes'] });
  };

  const [selectedIds, setSelectedIds] = useState<number[]>([]);
  useEffect(() => { setSelectedIds([]); }, [params]);

  const batchRemoval = useMutation({
    mutationFn: (selected: Part[]) => apiPost<void>('parts/remove',
      selected.map(({ id, stock_qty }) => ({ id, stock_qty }))),
    onSuccess: (_, selected) => {
      message.success(`已从物料库删除 ${selected.length} 种物料`);
      selected.forEach(({ id }) => {
        queryClient.removeQueries({ queryKey: ['part', id] });
        queryClient.removeQueries({ queryKey: ['stock-movements', id] });
      });
    },
    onError: error => message.error(errorMessage(error)),
    onSettled: () => { setSelectedIds([]); invalidateData(); },
  });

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
      queryClient.removeQueries({ queryKey: ['stock-movements', vars.part.id] });
      if (drawerPart?.id === vars.part.id) setDrawerOpen(false);
      if (adjustPart?.id === vars.part.id) setAdjustOpen(false);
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

  const openAdjust = (part: Part) => {
    setAdjustPart(part);
    setAdjustOpen(true);
  };

  const handleStockUpdated = (updated: Part) => {
    setAdjustPart(updated);
    setDrawerPart((prev) => (prev && prev.id === updated.id ? updated : prev));
    setEditingPart((prev) => (prev && prev.id === updated.id ? updated : prev));
  };

  const handleDelete = async (part: Part) => {
    try {
      await deleteMutation.mutateAsync({ part, force: false });
    } catch {
      // 冲突确认或错误提示由 onError 处理
    }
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
    setAttrConds([]);
    setFilterExpanded(false);
    setPage(1);
  };

  const attrCount = attrConds.length;
  const rows = partsQuery.data?.items ?? [];
  const selected = rows.filter(part => selectedIds.includes(part.id));
  const total = partsQuery.data?.total ?? 0;
  const statValue = (value: number | undefined) => (value == null ? '–' : formatCount(value));
  const hasActiveFilters =
    q !== '' ||
    searchText.trim() !== '' ||
    categoryId != null ||
    manufacturers.length > 0 ||
    packages.length > 0 ||
    projectId != null ||
    attrCount > 0;
  const activeCategoryName =
    categoryId != null ? sortedCategories.find((item) => item.id === categoryId)?.name : undefined;

  return (
    <div className="parts-page">
      <div className="page-head">
        <div>
          <Typography.Title level={3} className="page-title">
            物料库
          </Typography.Title>
          <div className="page-subtitle">
            按手头实物登记库存，工程用量在装配扣减后才从库存中扣除。
          </div>
        </div>
        <Space wrap>
          <Dropdown trigger={['click']} menu={{
            items: [{ key: 'bom', label: 'BOM 清单或工程文件' }, { key: 'project', label: '已有工程' }],
            onClick: ({ key }) => setSource(key),
          }}>
            <Button icon={<CloudUploadOutlined />}>导入 BOM / 工程</Button>
          </Dropdown>
          {source === 'bom' && (
            <ImportModal open library onClose={() => setSource(undefined)} onDone={() => setSource(undefined)} />
          )}
          {source === 'project' && (
            <ProjectLibraryImport onClose={() => setSource(undefined)} />
          )}
          <Button type="primary" icon={<PlusOutlined />} onClick={openCreateForm}>
            新增物料
          </Button>
        </Space>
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

      <div className="panel parts-filter-panel">
        <div className="parts-cat-chips" role="tablist" aria-label="物料分类">
          <button
            type="button"
            role="tab"
            aria-selected={categoryId == null}
            className={`cat-chip${categoryId == null ? ' is-active' : ''}`}
            onClick={() => selectCategory(null)}
          >
            <span className="cat-chip-name">全部</span>
            <span className="cat-chip-count">{statValue(stats?.parts)}</span>
          </button>
          {sortedCategories.map((category) => (
            <button
              key={category.id}
              type="button"
              role="tab"
              aria-selected={categoryId === category.id}
              className={`cat-chip${categoryId === category.id ? ' is-active' : ''}`}
              onClick={() => selectCategory(category.id)}
              title={category.name}
            >
              <span className="cat-chip-name">{category.name}</span>
              <span className="cat-chip-count">{formatCount(category.part_count)}</span>
            </button>
          ))}
        </div>

        <div className="parts-filter-row">
          <div className="parts-search">
            <Input.Search
              allowClear
              value={searchText}
              placeholder="搜索型号 / MPN / 立创料号 / 描述…"
              style={{ width: '100%' }}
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
          </div>
          <Select
            mode="multiple"
            allowClear
            showSearch
            optionFilterProp="label"
            maxTagCount="responsive"
            placeholder="品牌 / 厂家"
            value={manufacturers}
            options={manufacturerOptions}
            style={{ minWidth: 170, flex: '0 1 210px', maxWidth: 320 }}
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
            style={{ minWidth: 140, flex: '0 1 180px', maxWidth: 280 }}
            onChange={(values: string[]) => {
              setPackages(values);
              setPage(1);
            }}
          />
          <Select
            allowClear
            showSearch
            optionFilterProp="label"
            placeholder="所属工程"
            value={projectId}
            options={projectOptions}
            style={{ width: 170 }}
            onChange={(value: number | undefined) => {
              setProjectId(value ?? undefined);
              setPage(1);
            }}
          />
          <Select
            value={sort}
            options={SORT_OPTIONS}
            style={{ width: 132 }}
            onChange={(value: PartSort) => {
              if (!isPartSort(value)) return;
              setSort(value);
              setPage(1);
            }}
          />
          <Tooltip title={`当前${order === 'asc' ? '升序' : '降序'}，点击切换`}>
            <Button
              icon={order === 'asc' ? <SortAscendingOutlined /> : <SortDescendingOutlined />}
              onClick={() => {
                setOrder((prev) => (prev === 'asc' ? 'desc' : 'asc'));
                setPage(1);
              }}
              aria-label="切换升序 / 降序"
            />
          </Tooltip>
          <Select
            value={pageSize}
            options={PAGE_SIZES.map((size) => ({ value: size, label: `每页 ${size} 条` }))}
            style={{ width: 124 }}
            onChange={(value: number) => {
              setPageSize(value);
              setPage(1);
            }}
          />
          <Button
            type={filterExpanded || attrCount > 0 ? 'primary' : 'default'}
            icon={<FilterOutlined />}
            onClick={() => setFilterExpanded((prev) => !prev)}
          >
            属性筛选{attrCount > 0 ? `（${attrCount}）` : ''}
          </Button>
          <Button icon={<ReloadOutlined />} onClick={resetFilters} disabled={!hasActiveFilters}>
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

      <div className="parts-result-bar">
        {rows.length > 0 && (
          <Checkbox checked={selected.length === rows.length}
            indeterminate={selected.length > 0 && selected.length < rows.length}
            disabled={partsQuery.isPlaceholderData || batchRemoval.isPending}
            onChange={e => setSelectedIds(e.target.checked ? rows.map(p => p.id) : [])}>
            全选本页
          </Checkbox>
        )}
        {selected.length > 0 && (
          <Popconfirm title={`从物料库删除 ${selected.length} 种物料？`}
            description={`将清零共 ${formatCount(selected.reduce((n,p) => n+p.stock_qty,0))} 件库存，保留工程 BOM、图片和流水。`}
            okText="确认删除" cancelText="取消" okButtonProps={{ danger: true }}
            onConfirm={() => batchRemoval.mutate(selected)}>
            <Button danger size="small" disabled={partsQuery.isPlaceholderData}
              loading={batchRemoval.isPending} icon={<DeleteOutlined />}>批量删除（{selected.length}）</Button>
          </Popconfirm>
        )}
        <span className="muted">
          共 {formatCount(total)} 条
          {activeCategoryName ? ` · 分类：${activeCategoryName}` : ''}
          {rows.length > 0 ? ` · 本页 ${rows.length} 条` : ''}
        </span>
        {partsQuery.isFetching && !partsQuery.isLoading && <Spin size="small" />}
        {hasActiveFilters && (
          <Button type="link" size="small" onClick={resetFilters}>
            清空筛选
          </Button>
        )}
      </div>

      {partsQuery.isError && (
        <Alert
          type="error"
          showIcon
          style={{ marginBottom: 12 }}
          message="物料列表加载失败"
          description={errorMessage(partsQuery.error)}
          action={
            <Button size="small" onClick={() => partsQuery.refetch()}>
              重试
            </Button>
          }
        />
      )}

      {partsQuery.isLoading ? (
        <div className="parts-card-grid">
          {Array.from({ length: 8 }).map((_, index) => (
            <div className="part-card part-card-skeleton" key={index}>
              <Skeleton active title={{ width: '60%' }} paragraph={{ rows: 4 }} />
            </div>
          ))}
        </div>
      ) : rows.length > 0 ? (
        <div className="parts-card-grid">
          {rows.map((part) => (
            <PartCard
              key={part.id}
              part={part}
              selected={selectedIds.includes(part.id)}
              projects={partsQuery.data?.projects_by_part?.[part.id] ?? []}
              onSelect={checked => setSelectedIds(ids => checked ? [...ids, part.id] : ids.filter(id => id !== part.id))}
              onOpen={openDrawer}
              onEdit={openEditForm}
              onAdjust={openAdjust}
              onDelete={handleDelete}
            />
          ))}
        </div>
      ) : partsQuery.isError ? null : (
        <div className="panel parts-empty">
          {hasActiveFilters ? (
            <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="没有符合当前筛选条件的物料">
              <Space wrap>
                <Button onClick={resetFilters}>清空筛选</Button>
                <Button type="primary" onClick={openCreateForm}>
                  新增物料
                </Button>
              </Space>
            </Empty>
          ) : (
            <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="物料库暂无物料" />
          )}
        </div>
      )}

      {total > 0 && (
        <div className="parts-pagination">
          <Pagination
            current={page}
            pageSize={pageSize}
            total={total}
            showSizeChanger
            pageSizeOptions={PAGE_SIZES}
            showTotal={(count, range) => `共 ${formatCount(count)} 条 · 第 ${range[0]}-${range[1]} 条`}
            onChange={(nextPage, nextPageSize) => {
              const size = nextPageSize ?? pageSize;
              if (size !== pageSize) {
                setPageSize(size);
                setPage(1);
              } else {
                setPage(nextPage);
              }
            }}
          />
        </div>
      )}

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
      <StockAdjustModal
        open={adjustOpen}
        part={adjustPart}
        onCancel={() => setAdjustOpen(false)}
        onUpdated={handleStockUpdated}
      />
    </div>
  );
}
