import { useEffect, useMemo, useState } from 'react';
import {
  Alert,
  App,
  Button,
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
import { Link } from 'react-router-dom';
import { ApiRequestError, apiDelete, apiGet, errorMessage } from '../../api/client';
import type { FacetsResponse, Part, PartListResponse, Usage } from '../../api/types';
import AttributeFilter, { type AttrCondition } from '../../components/AttributeFilter';
import { serializeAttrConditions } from '../../components/attrFilter';
import PartDrawer from '../../components/PartDrawer';
import PartFormModal from '../../components/PartFormModal';
import StockAdjustModal from '../../components/StockAdjustModal';
import { useAttributeDefsQuery, useCategoriesQuery } from '../../components/queries';
import { useImportOpener } from '../../importContext';
import {
  categoryTagColor,
  displayAttrValue,
  formatCount,
  partDisplayName,
  projectNamesFromDetails,
  splitAttributeChips,
  stockBadgeText,
  stockStatus,
  stockStatusLabel,
  usageDetailText,
} from '../../components/partUtils';
import './parts.css';

type PartSort = 'updated_at' | 'available' | 'stock' | 'reserved' | 'value' | 'usage_count';
type UsageFilter = 'all' | 'used' | 'unused';
type StockFilter = 'all' | 'in' | 'low' | 'out' | 'over';

const PART_SORTS: PartSort[] = [
  'updated_at',
  'available',
  'stock',
  'reserved',
  'value',
  'usage_count',
];

const SORT_OPTIONS: Array<{ value: PartSort; label: string }> = [
  { value: 'updated_at', label: '更新时间' },
  { value: 'available', label: '可用量' },
  { value: 'stock', label: '现有库存' },
  { value: 'reserved', label: '已占用' },
  { value: 'value', label: '数值 / 型号' },
  { value: 'usage_count', label: '使用工程数' },
];

const STOCK_FILTER_OPTIONS: Array<{ value: StockFilter; label: string }> = [
  { value: 'all', label: '全部库存状态' },
  { value: 'in', label: '有可用库存' },
  { value: 'low', label: '低库存（可用 ≤ 0）' },
  { value: 'out', label: '缺货（现有 = 0）' },
  { value: 'over', label: '超占用（可用 < 0）' },
];

const USAGE_OPTIONS: Array<{ value: UsageFilter; label: string }> = [
  { value: 'all', label: '全部使用状态' },
  { value: 'used', label: '已使用' },
  { value: 'unused', label: '未使用' },
];

const PAGE_SIZES: number[] = [20, 40, 80];
const DEFAULT_PAGE_SIZE = 20;

function isPartSort(value: string): value is PartSort {
  return (PART_SORTS as string[]).includes(value);
}

// ---------------------------------------------------------------------------
// 卡片内的子组件
// ---------------------------------------------------------------------------

/** 库存徽章：可用 12 / 已占满 / 缺料 3 / 缺货。 */
function StockBadge({ part }: { part: Part }) {
  const status = stockStatus(part);
  return (
    <Tooltip title={stockStatusLabel(status)}>
      <span className={`stock-badge stock-badge-${status}`}>{stockBadgeText(part)}</span>
    </Tooltip>
  );
}

/** 参数行：label + 值（等宽字体，空值显示 —，料号可复制）。 */
function PartParamRow({
  label,
  value,
  mono = true,
  copyable = false,
}: {
  label: string;
  value: string | null | undefined;
  mono?: boolean;
  copyable?: boolean;
}) {
  const text = (value ?? '').trim();
  return (
    <div className="part-card-param">
      <span className="part-card-param-label">{label}</span>
      {text ? (
        copyable ? (
          <span
            className="part-card-param-value part-card-param-copy"
            onClick={(event) => event.stopPropagation()}
          >
            <Typography.Text
              code
              copyable={{ text, tooltips: ['复制料号', '已复制'] }}
              className="part-number"
            >
              {text}
            </Typography.Text>
          </span>
        ) : (
          <Tooltip title={text}>
            <span className={`part-card-param-value${mono ? ' mono' : ''}`}>{text}</span>
          </Tooltip>
        )
      ) : (
        <span className="part-card-param-value is-empty">—</span>
      )}
    </div>
  );
}

/** 属性 chips：前 5 个可见，其余折叠进 +N 的 Tooltip。 */
function PartAttributeChips({ part, max }: { part: Part; max: number }) {
  const { visible, hidden } = splitAttributeChips(part.attributes ?? [], max);
  const all = [...visible, ...hidden];
  if (visible.length === 0) return <div className="part-card-attrs is-empty muted">暂无属性</div>;
  return (
    <div className="part-card-attrs">
      {visible.map((attr) => (
        <Tooltip key={attr.key} title={`${attr.label}：${displayAttrValue(attr)}`}>
          <span className="attr-chip part-card-attr-chip">
            <b>{attr.label}</b>
            <span>{displayAttrValue(attr)}</span>
          </span>
        </Tooltip>
      ))}
      {hidden.length > 0 && (
        <Tooltip
          title={
            <div>
              {all.map((attr) => (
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

/** 工程 tag：可点击跳转工程详情；草稿工程虚线橙色标记，已扣减加「已扣减」标记。 */
function UsageTag({ usage }: { usage: Usage }) {
  const isDraft = usage.project_status === 'draft';
  return (
    <Tooltip title={usageDetailText(usage)}>
      <Link
        to={`/projects/${usage.project_id}`}
        className={`usage-tag${isDraft ? ' is-draft' : ''}${usage.consumed ? ' is-consumed' : ''}`}
        onClick={(event) => event.stopPropagation()}
      >
        <span className="usage-tag-name">{usage.project_name}</span>
        {isDraft && <span className="usage-tag-mark">草稿</span>}
        {usage.consumed && <span className="usage-tag-mark usage-tag-mark-consumed">已扣减</span>}
      </Link>
    </Tooltip>
  );
}

/** 工程 tags 区：最多展示 4 个，多出显示 +N（Tooltip 列全部）。 */
function PartUsageTags({ usage }: { usage: Usage[] }) {
  const list = usage ?? [];
  if (list.length === 0) return <div className="part-card-usage-empty muted">未用于任何工程</div>;
  const visible = list.slice(0, 4);
  const rest = list.slice(4);
  return (
    <div className="part-card-usage-tags">
      {visible.map((item) => (
        <UsageTag key={item.project_id} usage={item} />
      ))}
      {rest.length > 0 && (
        <Tooltip
          title={
            <div>
              {list.map((item) => (
                <div key={item.project_id}>
                  {item.project_name}（{usageDetailText(item)}）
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

interface PartCardProps {
  part: Part;
  onOpen: (part: Part) => void;
  onEdit: (part: Part) => void;
  onAdjust: (part: Part) => void;
  onDelete: (part: Part) => Promise<void> | void;
}

/** 物料卡片：分类 + 库存徽章 / 标题 / 参数 / 属性 / 库存三数 / 工程 tags / 操作。 */
function PartCard({ part, onOpen, onEdit, onAdjust, onDelete }: PartCardProps) {
  const status = stockStatus(part);
  // 缺料红条（超占用）优先于缺货灰条
  const flagClass =
    part.available_qty < 0 ? 'is-flag-over' : part.stock_qty <= 0 ? 'is-flag-out' : '';
  const availableClass =
    status === 'ok'
      ? 'is-ok'
      : status === 'low'
        ? 'is-low'
        : status === 'over'
          ? 'is-over'
          : 'is-out';
  return (
    <article className={`part-card${flagClass ? ` ${flagClass}` : ''}`} onClick={() => onOpen(part)}>
      <header className="part-card-head">
        <Tag
          color={categoryTagColor(part.category_name)}
          className="part-card-cat"
          title={part.category_name || '未分类'}
        >
          {part.category_name || '未分类'}
        </Tag>
        <StockBadge part={part} />
      </header>

      <div className="part-card-title" title={part.value || undefined}>
        {part.value || '（无型号）'}
      </div>
      {part.description ? (
        <div className="part-card-desc" title={part.description}>
          {part.description}
        </div>
      ) : null}

      <div className="part-card-params">
        <PartParamRow label="封装" value={part.package} />
        <PartParamRow label="品牌" value={part.manufacturer} mono={false} />
        <PartParamRow label="MPN" value={part.mpn} />
        <PartParamRow label="立创料号" value={part.supplier_part} copyable />
      </div>

      <PartAttributeChips part={part} max={5} />

      <div className="part-card-stock">
        <div className="part-card-stock-cell">
          <span className="part-card-stock-label">现有</span>
          <span className="part-card-stock-value">{formatCount(part.stock_qty)}</span>
        </div>
        <div className="part-card-stock-cell">
          <span className="part-card-stock-label">占用</span>
          <span className="part-card-stock-value">{formatCount(part.reserved_qty)}</span>
        </div>
        <div className={`part-card-stock-cell ${availableClass}`}>
          <span className="part-card-stock-label">可用</span>
          <span className="part-card-stock-value">{formatCount(part.available_qty)}</span>
        </div>
      </div>

      <div className="part-card-usage">
        <div className="part-card-usage-title">用于工程</div>
        <PartUsageTags usage={part.usage ?? []} />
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
            <Button type="text" size="small" danger icon={<DeleteOutlined />} aria-label="删除物料" />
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
  const { openImport } = useImportOpener();

  // ---- 筛选与分页状态 ----
  const [categoryId, setCategoryId] = useState<number | null>(null);
  const [searchText, setSearchText] = useState('');
  const [q, setQ] = useState('');
  const [stockFilter, setStockFilter] = useState<StockFilter>('all');
  const [manufacturers, setManufacturers] = useState<string[]>([]);
  const [packages, setPackages] = useState<string[]>([]);
  const [projectId, setProjectId] = useState<number | undefined>(undefined);
  const [usage, setUsage] = useState<UsageFilter>('all');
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
      stock: stockFilter !== 'all' ? stockFilter : undefined,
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
    [
      q,
      categoryId,
      stockFilter,
      manufacturers,
      packages,
      projectId,
      usage,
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
    setStockFilter('all');
    setManufacturers([]);
    setPackages([]);
    setProjectId(undefined);
    setUsage('all');
    setAttrConds([]);
    setFilterExpanded(false);
    setPage(1);
  };

  const attrCount = attrConds.length;
  const rows = partsQuery.data?.items ?? [];
  const total = partsQuery.data?.total ?? 0;
  const statValue = (value: number | undefined) => (value == null ? '–' : formatCount(value));
  const hasActiveFilters =
    q !== '' ||
    searchText.trim() !== '' ||
    categoryId != null ||
    stockFilter !== 'all' ||
    manufacturers.length > 0 ||
    packages.length > 0 ||
    projectId != null ||
    usage !== 'all' ||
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
            统一管理元器件物料、库存与关键属性；可用量 = 现有 − 已占用，工程占用自动汇总。
          </div>
        </div>
        <Space wrap>
          <Button icon={<CloudUploadOutlined />} onClick={() => openImport()}>
            导入 BOM / 工程
          </Button>
          <Button type="primary" icon={<PlusOutlined />} onClick={openCreateForm}>
            新增物料
          </Button>
        </Space>
      </div>

      <div className="stat-grid">
        <div className="stat-card">
          <div className="stat-label">物料总数</div>
          <div className="stat-value">{statValue(stats?.parts)}</div>
          <div className="stat-sub">全部物料条目</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">库存充足</div>
          <div className="stat-value">
            {statValue(stats ? Math.max(0, stats.parts - stats.low_stock_parts) : undefined)}
          </div>
          <div className="stat-sub">总库存 {statValue(stats?.total_stock)} 件</div>
        </div>
        <div className={`stat-card${(stats?.low_stock_parts ?? 0) > 0 ? ' is-warn' : ''}`}>
          <div className="stat-label">缺料预警</div>
          <div className="stat-value">{statValue(stats?.low_stock_parts)}</div>
          <div className="stat-sub">可用量 ≤ 0 的物料</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">工程数</div>
          <div className="stat-value">{statValue(stats?.projects)}</div>
          <div className="stat-sub">草稿 {statValue(stats?.draft_projects)}</div>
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
            value={stockFilter}
            options={STOCK_FILTER_OPTIONS}
            style={{ width: 168 }}
            onChange={(value: StockFilter) => {
              setStockFilter(value);
              setPage(1);
            }}
            aria-label="库存状态"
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
            value={usage}
            options={USAGE_OPTIONS}
            style={{ width: 126 }}
            onChange={(value: UsageFilter) => {
              setUsage(value);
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
        <span className="parts-result-title">物料卡片</span>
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
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description={
                stats && stats.parts === 0
                  ? '物料库还是空的，先新增物料或导入 BOM / 嘉立创工程吧'
                  : '没有物料'
              }
            >
              <Space wrap>
                <Button type="primary" icon={<PlusOutlined />} onClick={openCreateForm}>
                  新增物料
                </Button>
                <Button icon={<CloudUploadOutlined />} onClick={() => openImport()}>
                  导入 BOM / 工程
                </Button>
              </Space>
            </Empty>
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
