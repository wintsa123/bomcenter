import { useMemo, useState } from 'react';
import {
  Alert,
  App,
  Button,
  Empty,
  Input,
  Modal,
  Popconfirm,
  Result,
  Select,
  Space,
  Spin,
  Table,
  Tag,
  Tooltip,
  Typography,
} from 'antd';
import type { TableColumnsType } from 'antd';
import {
  ArrowLeftOutlined,
  CheckCircleOutlined,
  CloudUploadOutlined,
  DeleteOutlined,
  DownOutlined,
  DownloadOutlined,
  EditOutlined,
  FilterOutlined,
  MinusCircleOutlined,
  PlusOutlined,
  RightOutlined,
  SearchOutlined,
  UndoOutlined,
} from '@ant-design/icons';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link, useNavigate, useParams } from 'react-router-dom';
import {
  ApiRequestError,
  apiDelete,
  apiGet,
  apiPatch,
  apiPost,
  apiUrl,
  errorCode,
  errorMessage,
} from '../../api/client';
import type {
  BomItem,
  ConsumeResponse,
  FacetsResponse,
  Part,
  ProjectAssetMeta,
  ProjectDetail,
  ProjectSummary,
  StockShortage,
  UnconsumeResponse,
} from '../../api/types';
import AssetGallery from '../../components/AssetGallery';
import AttributeFilter, { type AttrCondition } from '../../components/AttributeFilter';
import { matchesAttrConditions } from '../../components/attrFilter';
import BomItemFormModal from '../../components/BomItemFormModal';
import PartDrawer from '../../components/PartDrawer';
import PartFormModal from '../../components/PartFormModal';
import ProjectFormModal from '../../components/ProjectFormModal';
import QtyEditor from '../../components/QtyEditor';
import { useAttributeDefsQuery, useCategoriesQuery } from '../../components/queries';
import {
  countDesignators,
  displayAttrValue,
  formatCount,
  formatDateTime,
  sourceTypeColor,
  sourceTypeLabel,
  splitAttributeChips,
} from '../../components/partUtils';
import { useImportOpener } from '../../importContext';
import './projects.css';

type ItemFormMode = 'create' | 'edit';

interface ItemFormState {
  open: boolean;
  mode: ItemFormMode;
  item: BomItem | null;
}

interface BomGroup {
  key: number;
  name: string;
  order: number;
  first: number;
  items: BomItem[];
  qty: number;
}

interface StatusBadge {
  label: string;
  color: string;
}

const LOCK_HINT = '该工程已装配扣减库存，BOM 已锁定；如需修改请先撤销扣减。';

/** 工程状态标签：草稿 → 橙；已扣减 → 绿；其余（正式且未扣减）→ 蓝「待装配」。 */
function projectStatusBadge(
  project: Pick<ProjectSummary, 'status' | 'stock_consumed'>,
): StatusBadge {
  if (project.status === 'draft') return { label: '草稿', color: 'orange' };
  if (project.stock_consumed) return { label: '已扣减', color: 'green' };
  return { label: '待装配', color: 'blue' };
}

/** 从 409 INSUFFICIENT_STOCK 的 details.shortages 中提取缺口列表（容错解析）。 */
function shortagesFromError(error: unknown): StockShortage[] {
  if (!(error instanceof ApiRequestError)) return [];
  const details = error.details;
  if (!details || typeof details !== 'object') return [];
  const raw = (details as { shortages?: unknown }).shortages;
  if (!Array.isArray(raw)) return [];
  const out: StockShortage[] = [];
  for (const entry of raw) {
    if (!entry || typeof entry !== 'object') continue;
    const item = entry as Partial<StockShortage>;
    if (
      typeof item.part_id !== 'number' ||
      typeof item.required !== 'number' ||
      typeof item.stock_qty !== 'number' ||
      typeof item.shortage !== 'number'
    ) {
      continue;
    }
    out.push({
      part_id: item.part_id,
      value: typeof item.value === 'string' ? item.value : '',
      package: typeof item.package === 'string' ? item.package : '',
      required: item.required,
      stock_qty: item.stock_qty,
      shortage: item.shortage,
    });
  }
  return out;
}

const SHORTAGE_COLUMNS: TableColumnsType<StockShortage> = [
  {
    title: '物料',
    key: 'part',
    render: (_value: unknown, record: StockShortage) => (
      <div className="bom-part-cell">
        <div className="part-cell-value">{record.value || '（无型号）'}</div>
        {record.package && <div className="part-cell-desc">{record.package}</div>}
      </div>
    ),
  },
  {
    title: '需求',
    dataIndex: 'required',
    key: 'required',
    width: 72,
    align: 'right',
    render: (value: number) => formatCount(value),
  },
  {
    title: '现有库存',
    dataIndex: 'stock_qty',
    key: 'stock_qty',
    width: 88,
    align: 'right',
    render: (value: number) => formatCount(value),
  },
  {
    title: '缺口',
    dataIndex: 'shortage',
    key: 'shortage',
    width: 72,
    align: 'right',
    render: (value: number) => (
      <span className="consume-shortage-num">{formatCount(value)}</span>
    ),
  },
];

export default function ProjectDetailPage() {
  const { message, modal } = App.useApp();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const params = useParams<{ id: string }>();
  const { openImport } = useImportOpener();

  const rawId = params.id ?? '';
  const parsedId = /^\d+$/.test(rawId) ? Number(rawId) : NaN;
  const validId = Number.isFinite(parsedId) && parsedId > 0;
  const projectId = validId ? parsedId : 0;

  // ---- 查询 ----
  const detailQuery = useQuery<ProjectDetail>({
    queryKey: ['project', projectId],
    queryFn: () => apiGet<ProjectDetail>(`projects/${projectId}`),
    enabled: validId,
  });
  const facetsQuery = useQuery<FacetsResponse>({
    queryKey: ['facets'],
    queryFn: () => apiGet<FacetsResponse>('facets'),
  });
  const categoriesQuery = useCategoriesQuery();
  const attributeDefsQuery = useAttributeDefsQuery();

  const project = detailQuery.data?.project;
  const items = useMemo<BomItem[]>(() => detailQuery.data?.items ?? [], [detailQuery.data]);
  const assets = useMemo<ProjectAssetMeta[]>(
    () => detailQuery.data?.assets ?? [],
    [detailQuery.data],
  );

  // 状态派生（project 加载前为 undefined，按「未锁」处理）。
  const isDraft = project?.status === 'draft';
  const isConsumed = project?.stock_consumed === true;
  const isLocked = isConsumed;

  const sortedCategories = useMemo(() => {
    const list = facetsQuery.data?.categories ?? categoriesQuery.data ?? [];
    return [...list].sort((a, b) => a.sort_order - b.sort_order || a.id - b.id);
  }, [facetsQuery.data, categoriesQuery.data]);

  // ---- 本地筛选状态 ----
  const [keyword, setKeyword] = useState('');
  const [categoryIds, setCategoryIds] = useState<number[]>([]);
  const [confirmFilter, setConfirmFilter] = useState('all');
  const [attrConds, setAttrConds] = useState<AttrCondition[]>([]);
  const [filterExpanded, setFilterExpanded] = useState(false);
  const [collapsedGroups, setCollapsedGroups] = useState<Record<number, boolean>>({});

  // ---- 抽屉 / 弹窗状态 ----
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [drawerPart, setDrawerPart] = useState<Part | null>(null);
  const [partFormOpen, setPartFormOpen] = useState(false);
  const [editingPart, setEditingPart] = useState<Part | null>(null);
  const [projectFormOpen, setProjectFormOpen] = useState(false);
  const [itemForm, setItemForm] = useState<ItemFormState>({
    open: false,
    mode: 'create',
    item: null,
  });

  // ---- 库存扣减 / 状态切换 ----
  const [activating, setActivating] = useState(false);
  const [consuming, setConsuming] = useState(false);
  const [unconsuming, setUnconsuming] = useState(false);
  const [shortageDialog, setShortageDialog] = useState<{
    shortages: StockShortage[];
    message: string;
  } | null>(null);

  // ---- 确认状态选项（来自当前工程实际数据）----
  const statusOptions = useMemo(() => {
    const values = new Set<string>();
    let hasEmpty = false;
    for (const item of items) {
      const status = (item.confirm_status ?? '').trim();
      if (status) values.add(status);
      else hasEmpty = true;
    }
    const options: Array<{ value: string; label: string }> = [
      { value: 'all', label: '全部确认状态' },
    ];
    for (const status of [...values].sort((a, b) => a.localeCompare(b, 'zh-CN'))) {
      options.push({ value: status, label: status });
    }
    if (hasEmpty) options.push({ value: '__empty__', label: '（未填写）' });
    return options;
  }, [items]);

  const hasActiveFilter =
    keyword.trim() !== '' ||
    categoryIds.length > 0 ||
    confirmFilter !== 'all' ||
    attrConds.length > 0;

  const resetFilters = () => {
    setKeyword('');
    setCategoryIds([]);
    setConfirmFilter('all');
    setAttrConds([]);
    setFilterExpanded(false);
  };

  // ---- 本地筛选（在已加载 items 上做，不重新请求）----
  const filteredItems = useMemo(() => {
    const kw = keyword.trim().toLowerCase();
    return items.filter((item) => {
      if (categoryIds.length > 0 && !categoryIds.includes(item.part.category_id)) return false;
      if (confirmFilter !== 'all') {
        const status = (item.confirm_status ?? '').trim();
        if (confirmFilter === '__empty__') {
          if (status !== '') return false;
        } else if (status !== confirmFilter) {
          return false;
        }
      }
      if (attrConds.length > 0 && !matchesAttrConditions(item.part.attributes ?? [], attrConds)) {
        return false;
      }
      if (kw) {
        const haystack = [
          item.designators,
          item.part.value,
          item.part.package,
          item.part.mpn,
          item.part.manufacturer,
          item.part.supplier,
          item.part.supplier_part,
          item.part.description,
          item.note,
          item.confirm_status,
          item.assembly,
        ]
          .join('\n')
          .toLowerCase();
        if (!haystack.includes(kw)) return false;
      }
      return true;
    });
  }, [items, keyword, categoryIds, confirmFilter, attrConds]);

  // ---- 按分类分组（facets.categories 的 sort_order 顺序，未知分类排后；保持后端行顺序）----
  const groups = useMemo<BomGroup[]>(() => {
    const orderById = new Map<number, number>();
    const nameById = new Map<number, string>();
    sortedCategories.forEach((category, index) => {
      orderById.set(category.id, index);
      nameById.set(category.id, category.name);
    });
    const map = new Map<number, BomGroup>();
    filteredItems.forEach((item, index) => {
      const categoryId = item.part.category_id;
      let group = map.get(categoryId);
      if (!group) {
        group = {
          key: categoryId,
          name: nameById.get(categoryId) ?? (item.part.category_name || '未分类'),
          order: orderById.get(categoryId) ?? Number.MAX_SAFE_INTEGER,
          first: index,
          items: [],
          qty: 0,
        };
        map.set(categoryId, group);
      }
      group.items.push(item);
      group.qty += item.qty;
    });
    return [...map.values()].sort((a, b) => a.order - b.order || a.first - b.first);
  }, [filteredItems, sortedCategories]);

  // ---- 变更后刷新 ----
  const invalidateProject = () => {
    queryClient.invalidateQueries({ queryKey: ['project', projectId] });
    queryClient.invalidateQueries({ queryKey: ['projects'] });
    queryClient.invalidateQueries({ queryKey: ['facets'] });
    queryClient.invalidateQueries({ queryKey: ['parts'] });
    queryClient.invalidateQueries({ queryKey: ['part'] });
    queryClient.invalidateQueries({ queryKey: ['categories'] });
  };

  // ---- mutations ----
  const qtyMutation = useMutation<BomItem, unknown, { item: BomItem; qty: number }>({
    mutationFn: ({ item, qty }) =>
      apiPatch<BomItem>(`projects/${projectId}/items/${item.id}`, { qty }),
    onSuccess: () => {
      invalidateProject();
    },
    onError: (error) => {
      message.error(errorMessage(error));
      if (errorCode(error) === 'PROJECT_CONSUMED') {
        queryClient.invalidateQueries({ queryKey: ['project', projectId] });
        queryClient.invalidateQueries({ queryKey: ['projects'] });
      }
    },
  });

  const deleteItemMutation = useMutation<void, unknown, BomItem>({
    mutationFn: (item) => apiDelete(`projects/${projectId}/items/${item.id}`),
    onSuccess: () => {
      message.success('已删除 BOM 行');
      invalidateProject();
    },
    onError: (error) => {
      message.error(errorMessage(error));
      if (errorCode(error) === 'PROJECT_CONSUMED') {
        queryClient.invalidateQueries({ queryKey: ['project', projectId] });
        queryClient.invalidateQueries({ queryKey: ['projects'] });
      }
    },
  });

  const deleteProjectMutation = useMutation<void, unknown, void>({
    mutationFn: () => apiDelete(`projects/${projectId}`),
    onSuccess: () => {
      message.success('工程已删除');
      queryClient.invalidateQueries({ queryKey: ['projects'] });
      queryClient.invalidateQueries({ queryKey: ['facets'] });
      queryClient.invalidateQueries({ queryKey: ['parts'] });
      queryClient.invalidateQueries({ queryKey: ['part'] });
      queryClient.removeQueries({ queryKey: ['project', projectId] });
      navigate('/projects', { replace: true });
    },
    onError: (error) => {
      message.error(errorMessage(error));
    },
  });

  // ---- 行内改数量：失败时 promise 拒绝，QtyEditor 回退显示 ----
  const handleQtySave = (item: BomItem, qty: number): Promise<void> =>
    qtyMutation.mutateAsync({ item, qty }).then(() => undefined);

  // ---- 交互 ----
  const openDrawer = (part: Part) => {
    setDrawerPart(part);
    setDrawerOpen(true);
  };

  const openCreateItem = () => {
    if (isLocked) {
      message.warning(LOCK_HINT);
      return;
    }
    setItemForm({ open: true, mode: 'create', item: null });
  };
  const openEditItem = (item: BomItem) => {
    if (isLocked) {
      message.warning(LOCK_HINT);
      return;
    }
    setItemForm({ open: true, mode: 'edit', item });
  };
  const closeItemForm = () => setItemForm((prev) => ({ ...prev, open: false }));

  const handleItemSaved = (_saved: BomItem, mode: ItemFormMode) => {
    setItemForm((prev) => ({ ...prev, open: false }));
    message.success(mode === 'create' ? '已添加 BOM 行' : '已保存 BOM 行');
    invalidateProject();
  };

  const openPartEdit = (part: Part) => {
    setEditingPart(part);
    setPartFormOpen(true);
  };

  const handlePartSaved = (saved: Part, reused: boolean) => {
    setPartFormOpen(false);
    if (reused) message.info('已复用已有物料');
    else message.success('物料已更新');
    setDrawerPart(saved);
    setDrawerOpen(true);
  };

  const handleProjectSaved = () => {
    setProjectFormOpen(false);
    message.success('工程信息已更新');
    queryClient.invalidateQueries({ queryKey: ['project', projectId] });
  };

  const handleExport = () => {
    const link = document.createElement('a');
    link.href = apiUrl(`projects/${projectId}/export.csv`);
    link.rel = 'noopener';
    link.style.display = 'none';
    document.body.appendChild(link);
    link.click();
    link.remove();
  };

  const toggleGroup = (key: number) => {
    setCollapsedGroups((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  // ---- 提前返回（所有 hooks 已在此之上）----
  if (!validId) {
    return (
      <Result
        status="error"
        title="工程不存在"
        subTitle="链接中的工程编号无效，请从工程列表重新进入。"
        extra={
          <Button type="primary" onClick={() => navigate('/projects')}>
            返回工程列表
          </Button>
        }
      />
    );
  }

  if (detailQuery.isLoading) {
    return (
      <div className="panel detail-placeholder">
        <Spin />
        <span className="muted">正在加载工程…</span>
      </div>
    );
  }

  if (detailQuery.isError) {
    const is404 =
      detailQuery.error instanceof ApiRequestError &&
      (detailQuery.error.status === 404 ||
        detailQuery.error.code === 'NOT_FOUND' ||
        detailQuery.error.code === 'PROJECT_NOT_FOUND');
    if (is404) {
      return (
        <Result
          status="404"
          title="工程不存在"
          subTitle={errorMessage(detailQuery.error)}
          extra={
            <Space wrap>
              <Button type="primary" onClick={() => navigate('/projects')}>
                返回工程列表
              </Button>
              <Button onClick={() => detailQuery.refetch()}>重试</Button>
            </Space>
          }
        />
      );
    }
    return (
      <Result
        status="error"
        title="加载工程失败"
        subTitle={errorMessage(detailQuery.error)}
        extra={
          <Space wrap>
            <Button type="primary" onClick={() => detailQuery.refetch()}>
              重试
            </Button>
            <Button onClick={() => navigate('/projects')}>返回工程列表</Button>
          </Space>
        }
      />
    );
  }

  if (!project) {
    return (
      <Result
        status="404"
        title="工程不存在"
        subTitle="未找到该工程。"
        extra={
          <Button type="primary" onClick={() => navigate('/projects')}>
            返回工程列表
          </Button>
        }
      />
    );
  }

  // ---- 库存操作（project 已确保存在）----
  const runConsume = async (allowNegative: boolean): Promise<'ok' | 'shortage' | 'error'> => {
    setConsuming(true);
    try {
      const res = await apiPost<ConsumeResponse>(`projects/${projectId}/consume`, {
        allow_negative: allowNegative,
      });
      const suffix = res.allow_negative ? '（允许负库存）' : '';
      message.success(
        `已扣减 ${formatCount(res.lines)} 行 / 共 ${formatCount(res.total_qty)} 件${suffix}`,
      );
      invalidateProject();
      return 'ok';
    } catch (error) {
      const code = errorCode(error);
      if (code === 'INSUFFICIENT_STOCK') {
        setShortageDialog({
          shortages: shortagesFromError(error),
          message: errorMessage(error),
        });
        return 'shortage';
      }
      message.error(errorMessage(error));
      if (code === 'PROJECT_CONSUMED' || code === 'PROJECT_DRAFT' || code === 'EMPTY_BOM') {
        // 工程状态可能已过期（例如在另一标签页被操作）：刷新详情与列表
        queryClient.invalidateQueries({ queryKey: ['project', projectId] });
        queryClient.invalidateQueries({ queryKey: ['projects'] });
      }
      return 'error';
    } finally {
      setConsuming(false);
    }
  };

  const handleConsume = () => {
    if (isLocked) return;
    modal.confirm({
      title: '装配扣减库存？',
      content: (
        <div>
          <p>将按本工程 BOM 全部行扣减库存并生成库存流水。</p>
          <p>扣减后 BOM 锁定，不能再增删改；可随时「撤销扣减」恢复库存。</p>
          <p className="muted">若库存不足会列出缺口，可选择强制扣减（允许负库存）。</p>
        </div>
      ),
      okText: '装配扣减',
      cancelText: '取消',
      onOk: async () => {
        await runConsume(false);
      },
    });
  };

  const handleForceConsume = async () => {
    const outcome = await runConsume(true);
    if (outcome !== 'error') setShortageDialog(null);
  };

  const handleUnconsume = () => {
    modal.confirm({
      title: '撤销装配扣减？',
      content: (
        <div>
          <p>将把本工程最近一次扣减的库存返还到物料现有库存，并生成一条撤销流水。</p>
          <p className="muted">撤销后 BOM 解除锁定，工程恢复为「待装配」状态。</p>
        </div>
      ),
      okText: '撤销扣减',
      cancelText: '取消',
      onOk: async () => {
        setUnconsuming(true);
        try {
          const res = await apiPost<UnconsumeResponse>(`projects/${projectId}/unconsume`, {});
          message.success(
            `已恢复库存：${formatCount(res.restored_lines)} 行 / 共 ${formatCount(res.restored_qty)} 件`,
          );
          invalidateProject();
        } catch (error) {
          message.error(errorMessage(error));
          if (errorCode(error) === 'PROJECT_NOT_CONSUMED') {
            queryClient.invalidateQueries({ queryKey: ['project', projectId] });
            queryClient.invalidateQueries({ queryKey: ['projects'] });
          }
        } finally {
          setUnconsuming(false);
        }
      },
    });
  };

  const handleActivate = () => {
    modal.confirm({
      title: '转为正式工程？',
      content: (
        <div>
          <p>转为正式后，该工程的 BOM 用量会占用库存（可用量 = 现有库存 − 已占用）。</p>
          <p className="muted">草稿工程不占用库存；转为正式后可继续执行「装配扣减库存」。</p>
        </div>
      ),
      okText: '转为正式',
      cancelText: '取消',
      onOk: async () => {
        setActivating(true);
        try {
          await apiPatch<ProjectSummary>(`projects/${projectId}`, { status: 'active' });
          message.success('已转为正式工程');
          invalidateProject();
        } catch (error) {
          message.error(errorMessage(error));
        } finally {
          setActivating(false);
        }
      },
    });
  };

  const statusBadge = projectStatusBadge(project);
  const deleteProjectDescription = isConsumed
    ? '该工程已扣减库存，删除不会自动返还库存，建议先撤销扣减。删除后将移除该工程的 BOM 行；物料库中的物料会保留。此操作不可恢复。'
    : '将移除该工程的 BOM 行；物料库中的物料会保留。此操作不可恢复。';

  // ---- BOM 表格列 ----
  const columns: TableColumnsType<BomItem> = [
    {
      title: '位号',
      key: 'designators',
      dataIndex: 'designators',
      width: 126,
      render: (value: string) =>
        value ? <span className="bom-designators">{value}</span> : <span className="muted">—</span>,
    },
    {
      title: '数量',
      key: 'qty',
      dataIndex: 'qty',
      width: 114,
      render: (_value: number, record: BomItem) => (
        <QtyEditor
          value={record.qty}
          designatorCount={countDesignators(record.designators)}
          disabled={isLocked}
          onSave={(qty) => handleQtySave(record, qty)}
        />
      ),
    },
    {
      title: '数值 / 型号',
      key: 'part',
      width: 200,
      render: (_value: unknown, record: BomItem) => {
        const part = record.part;
        const others = (part.usage ?? []).filter((usage) => usage.project_id !== projectId);
        return (
          <div className="bom-part-cell">
            <div
              className="part-cell-value clickable"
              onClick={() => openDrawer(part)}
              title="查看物料详情"
            >
              {part.value || '（无型号）'}
            </div>
            {part.mpn && (
              <div className="part-cell-desc" title={part.mpn}>
                {part.mpn}
              </div>
            )}
            {part.description && (
              <Tooltip title={part.description}>
                <div className="part-cell-desc">{part.description}</div>
              </Tooltip>
            )}
            {others.length > 0 && (
              <Tooltip
                title={
                  <div>
                    {others.map((usage) => (
                      <div key={usage.project_id}>
                        {usage.project_name}（数量 {usage.qty}
                        {usage.designators ? `，位号 ${usage.designators}` : ''}）
                      </div>
                    ))}
                  </div>
                }
              >
                <span className="bom-other-usage">还用于 {others.length} 个工程</span>
              </Tooltip>
            )}
          </div>
        );
      },
    },
    {
      title: '封装',
      key: 'package',
      width: 80,
      render: (_value: unknown, record: BomItem) =>
        record.part.package ? (
          <span className="nowrap">{record.part.package}</span>
        ) : (
          <span className="muted">—</span>
        ),
    },
    {
      title: '品牌 / 厂家',
      key: 'manufacturer',
      width: 104,
      render: (_value: unknown, record: BomItem) =>
        record.part.manufacturer ? (
          <span>{record.part.manufacturer}</span>
        ) : (
          <span className="muted">—</span>
        ),
    },
    {
      title: '立创料号',
      key: 'supplier_part',
      width: 122,
      render: (_value: unknown, record: BomItem) =>
        record.part.supplier_part ? (
          <Typography.Text
            code
            copyable={{ text: record.part.supplier_part, tooltips: ['复制料号', '已复制'] }}
            className="part-number"
          >
            {record.part.supplier_part}
          </Typography.Text>
        ) : (
          <span className="muted">—</span>
        ),
    },
    {
      title: '特殊属性',
      key: 'attributes',
      width: 212,
      render: (_value: unknown, record: BomItem) => {
        const { visible, hidden } = splitAttributeChips(record.part.attributes ?? [], 4);
        if (visible.length === 0) return <span className="muted">—</span>;
        return (
          <div className="bom-attr-cell">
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
      },
    },
    {
      title: '装配',
      key: 'assembly',
      dataIndex: 'assembly',
      width: 72,
      render: (value: string) =>
        value ? <span>{value}</span> : <span className="muted">—</span>,
    },
    {
      title: '确认状态',
      key: 'confirm_status',
      dataIndex: 'confirm_status',
      width: 88,
      render: (value: string) =>
        value ? <Tag>{value}</Tag> : <span className="muted">—</span>,
    },
    {
      title: '备注',
      key: 'note',
      dataIndex: 'note',
      width: 104,
      render: (value: string) =>
        value ? (
          <Tooltip title={value}>
            <span className="bom-note">{value}</span>
          </Tooltip>
        ) : (
          <span className="muted">—</span>
        ),
    },
    {
      title: '操作',
      key: 'actions',
      width: isLocked ? 72 : 128,
      fixed: 'right',
      render: (_value: unknown, record: BomItem) => (
        <Space size={0} className="bom-row-actions">
          {!isLocked && (
            <Button type="link" size="small" onClick={() => openEditItem(record)}>
              编辑
            </Button>
          )}
          <Button type="link" size="small" onClick={() => openDrawer(record.part)}>
            详情
          </Button>
          {!isLocked && (
            <Popconfirm
              title="删除该 BOM 行？"
              description="仅从本工程移除，不影响物料库。"
              okText="删除"
              cancelText="取消"
              okButtonProps={{ danger: true }}
              onConfirm={async () => {
                try {
                  await deleteItemMutation.mutateAsync(record);
                } catch {
                  // 错误已在 onError 中提示
                }
              }}
            >
              <Button type="link" size="small" danger>
                删除
              </Button>
            </Popconfirm>
          )}
        </Space>
      ),
    },
  ];

  const attrCount = attrConds.length;

  return (
    <div>
      <Link to="/projects" className="back-link">
        <ArrowLeftOutlined /> 返回工程列表
      </Link>

      <div className="page-head project-detail-head">
        <div className="project-head-main">
          <div className="project-head-title-row">
            <Typography.Title
              level={3}
              className="page-title clickable project-head-name"
              title={`${project.name}（点击编辑工程名称与描述）`}
              onClick={() => setProjectFormOpen(true)}
            >
              {project.name}
            </Typography.Title>
            <Tooltip title="编辑工程名称与描述">
              <Button
                type="text"
                size="small"
                icon={<EditOutlined />}
                onClick={() => setProjectFormOpen(true)}
                aria-label="编辑工程"
              />
            </Tooltip>
            <Tag color={sourceTypeColor(project.source_type)}>
              {sourceTypeLabel(project.source_type)}
            </Tag>
            <Tag color={statusBadge.color}>{statusBadge.label}</Tag>
          </div>
          <div className="page-subtitle">
            更新于 {formatDateTime(project.updated_at)} · 创建于 {formatDateTime(project.created_at)}
            {project.source_file ? ` · 来源文件 ${project.source_file}` : ''}
            {isConsumed && project.consumed_at
              ? ` · 装配扣减于 ${formatDateTime(project.consumed_at)}`
              : ''}
          </div>
          {project.description && (
            <div className="project-head-desc">{project.description}</div>
          )}
        </div>
        <Space wrap>
          {isDraft && (
            <Button
              type="primary"
              icon={<CheckCircleOutlined />}
              loading={activating}
              onClick={handleActivate}
            >
              转为正式
            </Button>
          )}
          {!isDraft && !isConsumed && (
            <Button
              type="primary"
              icon={<MinusCircleOutlined />}
              loading={consuming}
              onClick={handleConsume}
            >
              装配扣减库存
            </Button>
          )}
          {isConsumed && (
            <Button icon={<UndoOutlined />} loading={unconsuming} onClick={handleUnconsume}>
              撤销扣减
            </Button>
          )}
          {isLocked ? (
            <Tooltip title={LOCK_HINT}>
              <span>
                <Button icon={<CloudUploadOutlined />} disabled>
                  导入更新
                </Button>
              </span>
            </Tooltip>
          ) : (
            <Button icon={<CloudUploadOutlined />} onClick={() => openImport(project.id)}>
              导入更新
            </Button>
          )}
          <Button icon={<DownloadOutlined />} onClick={handleExport}>
            导出 CSV
          </Button>
          {isLocked ? (
            <Tooltip title={LOCK_HINT}>
              <span>
                <Button icon={<PlusOutlined />} disabled>
                  手动新增行
                </Button>
              </span>
            </Tooltip>
          ) : (
            <Button icon={<PlusOutlined />} onClick={openCreateItem}>
              手动新增行
            </Button>
          )}
          <Popconfirm
            title="删除工程？"
            description={deleteProjectDescription}
            okText="删除"
            cancelText="取消"
            okButtonProps={{ danger: true }}
            onConfirm={async () => {
              try {
                await deleteProjectMutation.mutateAsync();
              } catch {
                // 错误已在 onError 中提示
              }
            }}
          >
            <Button danger icon={<DeleteOutlined />} loading={deleteProjectMutation.isPending}>
              删除工程
            </Button>
          </Popconfirm>
        </Space>
      </div>

      {isLocked && (
        <Alert
          className="project-alert"
          type="warning"
          showIcon
          message={LOCK_HINT}
          description={
            project.consumed_at ? `装配扣减时间：${formatDateTime(project.consumed_at)}` : undefined
          }
          action={
            <Button
              size="small"
              icon={<UndoOutlined />}
              loading={unconsuming}
              onClick={handleUnconsume}
            >
              撤销扣减
            </Button>
          }
        />
      )}
      {!isConsumed && project.shortage_count > 0 && (
        <Alert
          className="project-alert"
          type="warning"
          showIcon
          message={`缺料 ${formatCount(project.shortage_count)} 行：库存可用量不足；可到物料库查看，装配扣减时会校验库存。`}
          description={
            isDraft
              ? '当前为草稿工程：草稿不占用库存，转为正式后才会参与占用与缺料判定。'
              : undefined
          }
        />
      )}

      {assets.length > 0 ? (
        <div className="panel project-assets-panel">
          <div className="project-assets-head">
            <span className="project-assets-title">原理图 / PCB 预览</span>
            <span className="project-assets-sub">共 {assets.length} 张，点击图片可全屏放大</span>
          </div>
          <AssetGallery projectId={project.id} assets={assets} />
        </div>
      ) : (
        project.source_type.startsWith('jlc') && (
          <div className="project-assets-empty">
            该工程没有原理图/PCB 预览图（仅嘉立创工程文件包含）
          </div>
        )
      )}

      <div className="bom-stats">
        <span className="bom-stat">
          行数 <b>{formatCount(project.line_count)}</b>
        </span>
        <span className="bom-stat">
          物料数 <b>{formatCount(project.part_count)}</b>
        </span>
        <span className="bom-stat">
          总数量 <b>{formatCount(project.total_qty)}</b>
        </span>
        <span className="bom-stat">
          分类数 <b>{formatCount(project.category_count)}</b>
        </span>
        {project.shortage_count > 0 && !isConsumed && (
          <span className="bom-stat is-shortage">
            缺料 <b>{formatCount(project.shortage_count)}</b> 行
          </span>
        )}
        {hasActiveFilter && (
          <span className="bom-stat is-filtered">
            筛选后 <b>{formatCount(filteredItems.length)}</b> 行
          </span>
        )}
      </div>

      <div className="panel bom-filter-panel">
        <div className="filter-bar">
          <Input
            allowClear
            prefix={<SearchOutlined />}
            placeholder="筛选：位号 / 型号 / 封装 / MPN / 料号 / 备注…"
            value={keyword}
            style={{ width: 290 }}
            onChange={(event) => setKeyword(event.target.value)}
          />
          <Select
            mode="multiple"
            allowClear
            showSearch
            optionFilterProp="label"
            maxTagCount="responsive"
            placeholder="分类"
            value={categoryIds}
            options={sortedCategories.map((category) => ({
              value: category.id,
              label: category.name,
            }))}
            style={{ minWidth: 150, flex: '0 1 210px' }}
            onChange={(values: number[]) => setCategoryIds(values)}
          />
          <Select
            value={confirmFilter}
            options={statusOptions}
            style={{ width: 168 }}
            onChange={(value: string) => setConfirmFilter(value)}
          />
          <Button
            type={filterExpanded || attrCount > 0 ? 'primary' : 'default'}
            icon={<FilterOutlined />}
            onClick={() => setFilterExpanded((prev) => !prev)}
          >
            属性筛选{attrCount > 0 ? `（${attrCount}）` : ''}
          </Button>
          <Button onClick={resetFilters} disabled={!hasActiveFilter}>
            重置筛选
          </Button>
          <span className="muted bom-filter-count">
            显示 {formatCount(filteredItems.length)} / {formatCount(items.length)} 行
          </span>
        </div>
        {(filterExpanded || attrCount > 0) && (
          <div className="bom-filter-attr">
            <AttributeFilter
              facets={facetsQuery.data?.attributes ?? []}
              value={attrConds}
              onChange={(next) => setAttrConds(next)}
              compact
            />
          </div>
        )}
      </div>

      {groups.length === 0 ? (
        <div className="panel bom-empty">
          {items.length === 0 ? (
            <Empty description="该工程还没有 BOM 行">
              {!isLocked && (
                <Space wrap>
                  <Button type="primary" icon={<PlusOutlined />} onClick={openCreateItem}>
                    手动新增行
                  </Button>
                  <Button icon={<CloudUploadOutlined />} onClick={() => openImport(project.id)}>
                    导入 BOM
                  </Button>
                </Space>
              )}
            </Empty>
          ) : (
            <Empty description="没有符合当前筛选条件的 BOM 行">
              <Button onClick={resetFilters}>重置筛选</Button>
            </Empty>
          )}
        </div>
      ) : (
        groups.map((group) => {
          const collapsed = !!collapsedGroups[group.key];
          return (
            <div className="bom-group" key={group.key}>
              <div
                className="bom-group-head"
                role="button"
                tabIndex={0}
                title={collapsed ? '点击展开分类' : '点击折叠分类'}
                onClick={() => toggleGroup(group.key)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter' || event.key === ' ') {
                    event.preventDefault();
                    toggleGroup(group.key);
                  }
                }}
              >
                {collapsed ? <RightOutlined /> : <DownOutlined />}
                <span>{group.name}</span>
                <span className="count">
                  {formatCount(group.items.length)} 行 · 数量小计 {formatCount(group.qty)}
                </span>
              </div>
              {!collapsed && (
                <div className="bom-group-table">
                  <Table<BomItem>
                    className="bom-table"
                    rowKey="id"
                    size="small"
                    bordered
                    pagination={false}
                    columns={columns}
                    dataSource={group.items}
                    scroll={{ x: 1354 }}
                  />
                </div>
              )}
            </div>
          );
        })
      )}

      {facetsQuery.isError && (
        <Alert
          type="warning"
          showIcon
          style={{ marginTop: 12 }}
          message="分类与属性筛选项加载失败，分组顺序可能不准确"
          description={errorMessage(facetsQuery.error)}
          action={
            <Button size="small" onClick={() => facetsQuery.refetch()}>
              重试
            </Button>
          }
        />
      )}

      <Modal
        open={shortageDialog !== null}
        title="库存不足，无法直接扣减"
        width={640}
        okText="仍要强制扣减（允许负库存）"
        okButtonProps={{ danger: true }}
        cancelText="取消"
        confirmLoading={consuming}
        maskClosable={!consuming}
        keyboard={!consuming}
        onOk={() => {
          void handleForceConsume();
        }}
        onCancel={() => {
          if (!consuming) setShortageDialog(null);
        }}
      >
        {shortageDialog && (
          <div className="consume-shortage">
            <Alert
              type="warning"
              showIcon
              message={shortageDialog.message || '库存不足'}
              description={
                shortageDialog.shortages.length > 0
                  ? `以下 ${shortageDialog.shortages.length} 种物料的现有库存不足以覆盖本工程 BOM 用量：`
                  : '后端未返回缺料明细，请到物料库核对可用量。'
              }
            />
            {shortageDialog.shortages.length > 0 && (
              <Table<StockShortage>
                className="consume-shortage-table"
                rowKey="part_id"
                size="small"
                bordered
                pagination={false}
                dataSource={shortageDialog.shortages}
                columns={SHORTAGE_COLUMNS}
                scroll={{ x: 420 }}
              />
            )}
            <div className="consume-shortage-hint">
              「仍要强制扣减」会把库存扣成负数并生成流水，之后可在本页「撤销扣减」恢复。
            </div>
          </div>
        )}
      </Modal>

      <PartDrawer
        open={drawerOpen}
        part={drawerPart}
        attributeDefs={attributeDefsQuery.data}
        onClose={() => setDrawerOpen(false)}
        onEdit={openPartEdit}
      />
      <PartFormModal
        open={partFormOpen}
        part={editingPart}
        categories={sortedCategories}
        attributeDefs={attributeDefsQuery.data ?? []}
        onCancel={() => setPartFormOpen(false)}
        onSaved={handlePartSaved}
      />
      <BomItemFormModal
        open={itemForm.open}
        mode={itemForm.mode}
        projectId={projectId}
        item={itemForm.item}
        onCancel={closeItemForm}
        onSaved={handleItemSaved}
      />
      <ProjectFormModal
        open={projectFormOpen}
        project={project}
        onCancel={() => setProjectFormOpen(false)}
        onSaved={handleProjectSaved}
      />
    </div>
  );
}
