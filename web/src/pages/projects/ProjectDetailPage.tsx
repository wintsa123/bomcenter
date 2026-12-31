import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Alert,
  App,
  Button,
  Empty,
  Modal,
  Popconfirm,
  Result,
  Space,
  Spin,
  Table,
  Tag,
  Tooltip,
  Typography,
} from 'antd';
import type { TableColumnsType } from 'antd';
import { AgGridReact } from 'ag-grid-react';
import type {
  CellContextMenuEvent,
  ColDef,
  GetRowIdParams,
  ICellRendererParams,
  RowClassRules,
} from 'ag-grid-community';
import {
  ArrowLeftOutlined,
  CloudUploadOutlined,
  CompassOutlined,
  DeleteOutlined,
  DownloadOutlined,
  EditOutlined,
  InboxOutlined,
  MinusCircleOutlined,
  PlusOutlined,
  UndoOutlined,
} from '@ant-design/icons';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link, useNavigate, useParams } from 'react-router-dom';
import {
  ApiRequestError,
  apiDelete,
  apiGet,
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
import AddToLibraryModal from '../../components/AddToLibraryModal';

import BomItemFormModal from '../../components/BomItemFormModal';
import PartDrawer from '../../components/PartDrawer';
import PartFormModal from '../../components/PartFormModal';
import ProjectFormModal from '../../components/ProjectFormModal';
import { useAttributeDefsQuery, useCategoriesQuery } from '../../components/queries';
import {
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

/** 复制文本到剪贴板（优先 Clipboard API，降级到 execCommand）。 */
async function copyTextToClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // 继续走降级方案
  }
  try {
    const textarea = document.createElement('textarea');
    textarea.value = text;
    textarea.style.position = 'fixed';
    textarea.style.left = '-9999px';
    textarea.style.top = '0';
    document.body.appendChild(textarea);
    textarea.focus();
    textarea.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(textarea);
    return ok;
  } catch {
    return false;
  }
}

/** 把一行 BOM 整理为制表符分隔文本（便于粘贴到 Excel）。 */
function bomRowToTsv(item: BomItem): string {
  const part = item.part;
  return [
    item.designators,
    String(item.qty),
    part.value,
    part.package,
    part.mpn,
    part.manufacturer,
    part.supplier_part,
    String(part.stock_qty),
    item.assembly,
    item.confirm_status,
    item.note,
  ].join('\t');
}

interface ContextMenuState {
  x: number;
  y: number;
  row: BomItem;
  colId: string;
  value: string;
}

interface StatusBadge {
  label: string;
  color: string;
}

const LOCK_HINT = '该工程已装配扣减库存，BOM 已锁定；如需修改请先撤销扣减。';

const Board3DViewer = lazy(() => import('../../components/Board3DViewer'));

function projectStatusBadge(
  project: Pick<ProjectSummary, 'stock_consumed'>,
): StatusBadge {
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
  const isConsumed = project?.stock_consumed === true;
  const isLocked = isConsumed;

  const sortedCategories = useMemo(() => {
    const list = facetsQuery.data?.categories ?? categoriesQuery.data ?? [];
    return [...list].sort((a, b) => a.sort_order - b.sort_order || a.id - b.id);
  }, [facetsQuery.data, categoriesQuery.data]);

  // ---- 抽屉 / 弹窗状态 ----
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [drawerPart, setDrawerPart] = useState<Part | null>(null);
  const [partFormOpen, setPartFormOpen] = useState(false);
  const [editingPart, setEditingPart] = useState<Part | null>(null);
  const [projectFormOpen, setProjectFormOpen] = useState(false);
  const [viewer3dOpen, setViewer3dOpen] = useState(false);
  const [libraryItems, setLibraryItems] = useState<BomItem[]>();
  const gridRef = useRef<AgGridReact<BomItem>>(null);
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);
  const [itemForm, setItemForm] = useState<ItemFormState>({
    open: false,
    mode: 'create',
    item: null,
  });

  // ---- 库存扣减 / 状态切换 ----
  const [consuming, setConsuming] = useState(false);
  const [unconsuming, setUnconsuming] = useState(false);
  const [shortageDialog, setShortageDialog] = useState<{
    shortages: StockShortage[];
    message: string;
  } | null>(null);

  // 自定义右键菜单：复制单元格 / 复制整行 / 复制位号
  const handleCellContextMenu = useCallback((event: CellContextMenuEvent<BomItem>) => {
    const native = event.event as MouseEvent | undefined;
    const row = event.data;
    if (!row) return;
    native?.preventDefault?.();
    const colId = event.column?.getColId() ?? '';
    const raw = event.value;
    const value =
      raw == null
        ? ''
        : typeof raw === 'object'
          ? JSON.stringify(raw)
          : String(raw);
    setContextMenu({
      x: native?.clientX ?? 0,
      y: native?.clientY ?? 0,
      row,
      colId,
      value,
    });
  }, []);

  // 点击别处 / 滚动 / Esc 关闭右键菜单
  useEffect(() => {
    if (!contextMenu) return undefined;
    const close = () => setContextMenu(null);
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') close();
    };
    window.addEventListener('mousedown', close);
    window.addEventListener('scroll', close, true);
    window.addEventListener('resize', close);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('mousedown', close);
      window.removeEventListener('scroll', close, true);
      window.removeEventListener('resize', close);
      window.removeEventListener('keydown', onKey);
    };
  }, [contextMenu]);

  const handleContextMenuCopy = async (text: string, successText: string) => {
    const ok = await copyTextToClipboard(text);
    if (ok) message.success(successText);
    else message.error('复制失败，请手动选择文本复制');
    setContextMenu(null);
  };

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

  // ---- BOM 明细列（AG Grid：单一表格，不区分物料类型；列头筛选 + 顶部筛选）----
  const columnDefs = useMemo<ColDef<BomItem>[]>(
    () => [
      {
        headerName: '位号',
        field: 'designators',
        colId: 'designators',
        width: 140,
        minWidth: 90,
        filter: 'agTextColumnFilter',
        cellRenderer: (params: ICellRendererParams<BomItem>) =>
          params.value ? (
            <span className="bom-designators">{params.value}</span>
          ) : (
            <span className="muted">—</span>
          ),
      },
      {
        headerName: '数量',
        field: 'qty',
        colId: 'qty',
        width: 82,
        minWidth: 70,
        filter: 'agNumberColumnFilter',
        valueGetter: (params) => (params.data?.designators ? params.data.qty : params.data?.qty ?? 0),
        cellRenderer: (params: ICellRendererParams<BomItem>) => (
          <span className="bom-qty-cell" title="数量由位号数自动决定">
            {formatCount(params.value ?? 0)}
          </span>
        ),
      },
      {
        headerName: '数值 / 型号',
        colId: 'part',
        width: 230,
        minWidth: 160,
        filter: 'agTextColumnFilter',
        valueGetter: (params) => {
          const part = params.data?.part;
          if (!part) return '';
          return [part.value, part.mpn, part.description, part.supplier_part]
            .filter((s) => s && s.trim() !== '')
            .join(' ');
        },
        cellRenderer: (params: ICellRendererParams<BomItem>) => {
          const record = params.data;
          if (!record) return null;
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
              {!part.in_library && (
                <Tooltip title="该物料尚未加入物料库（仅存在于本工程 BOM）；可在上方「BOM 导入物料库」批量入库">
                  <Tag color="orange" className="bom-pending-tag">
                    未入库
                  </Tag>
                </Tooltip>
              )}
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
        headerName: '分类',
        colId: 'category',
        width: 110,
        minWidth: 90,
        filter: 'agTextColumnFilter',
        valueGetter: (params) => params.data?.part.category_name || '未分类',
        cellRenderer: (params: ICellRendererParams<BomItem>) => (
          <Tag color="blue">{params.value}</Tag>
        ),
      },
      {
        headerName: '封装',
        colId: 'package',
        width: 110,
        minWidth: 80,
        filter: 'agTextColumnFilter',
        valueGetter: (params) => params.data?.part.package || '',
        cellRenderer: (params: ICellRendererParams<BomItem>) =>
          params.value ? (
            <span className="nowrap">{params.value}</span>
          ) : (
            <span className="muted">—</span>
          ),
      },
      {
        headerName: '品牌 / 厂家',
        colId: 'manufacturer',
        width: 120,
        minWidth: 90,
        filter: 'agTextColumnFilter',
        valueGetter: (params) => params.data?.part.manufacturer || '',
        cellRenderer: (params: ICellRendererParams<BomItem>) =>
          params.value ? <span>{params.value}</span> : <span className="muted">—</span>,
      },
      {
        headerName: '立创料号',
        colId: 'supplier_part',
        width: 130,
        minWidth: 100,
        filter: 'agTextColumnFilter',
        valueGetter: (params) => params.data?.part.supplier_part || '',
        cellRenderer: (params: ICellRendererParams<BomItem>) => {
          const value = params.data?.part.supplier_part;
          return value ? (
            <Typography.Text
              code
              copyable={{ text: value, tooltips: ['复制料号', '已复制'] }}
              className="part-number"
            >
              {value}
            </Typography.Text>
          ) : (
            <span className="muted">—</span>
          );
        },
      },
      {
        headerName: '库存',
        colId: 'stock',
        width: 120,
        minWidth: 95,
        filter: 'agNumberColumnFilter',
        valueGetter: (params) => params.data?.part.stock_qty ?? 0,
        cellRenderer: (params: ICellRendererParams<BomItem>) => {
          const record = params.data;
          if (!record) return null;
          const stock = record.part.stock_qty;
          return (
            <div className="bom-available-cell">
              <span className={stock <= 0 ? 'bom-available-neg' : 'bom-available-pos'}>
                {formatCount(stock)}
              </span>
              {record.is_shortage && (
                <span className="bom-shortage-chip" title={`缺少 ${record.shortage_qty}`}>
                  缺 {formatCount(record.shortage_qty)}
                </span>
              )}
            </div>
          );
        },
      },
      {
        headerName: '特殊属性',
        colId: 'attributes',
        width: 220,
        minWidth: 150,
        filter: false,
        valueGetter: (params) =>
          (params.data?.part.attributes ?? [])
            .map((attr) => `${attr.label}:${displayAttrValue(attr)}`)
            .join('; '),
        cellRenderer: (params: ICellRendererParams<BomItem>) => {
          const record = params.data;
          if (!record) return null;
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
        headerName: '装配',
        field: 'assembly',
        colId: 'assembly',
        width: 90,
        minWidth: 70,
        filter: 'agTextColumnFilter',
        valueGetter: (params) => (params.data?.assembly ?? '').trim(),
        cellRenderer: (params: ICellRendererParams<BomItem>) =>
          params.value ? <span>{params.value}</span> : <span className="muted">—</span>,
      },
      {
        headerName: '确认状态',
        field: 'confirm_status',
        colId: 'confirm_status',
        width: 110,
        minWidth: 90,
        filter: 'agTextColumnFilter',
        valueGetter: (params) => (params.data?.confirm_status ?? '').trim(),
        cellRenderer: (params: ICellRendererParams<BomItem>) =>
          params.value ? <Tag>{params.value}</Tag> : <span className="muted">—</span>,
      },
      {
        headerName: '备注',
        field: 'note',
        colId: 'note',
        width: 120,
        minWidth: 80,
        filter: 'agTextColumnFilter',
        valueGetter: (params) => (params.data?.note ?? '').trim(),
        cellRenderer: (params: ICellRendererParams<BomItem>) =>
          params.value ? (
            <Tooltip title={params.value}>
              <span className="bom-note">{params.value}</span>
            </Tooltip>
          ) : (
            <span className="muted">—</span>
          ),
      },
      {
        headerName: '操作',
        colId: 'actions',
        width: isLocked ? 116 : 206,
        minWidth: 90,
        pinned: 'right',
        filter: false,
        resizable: false,
        sortable: false,
        cellRenderer: (params: ICellRendererParams<BomItem>) => {
          const record = params.data;
          if (!record) return null;
          return (
            <Space size={0} className="bom-row-actions">
              <Button type="link" size="small" onClick={() => setLibraryItems([record])}>入库</Button>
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
          );
        },
      },
    ],
    // 回调闭包使用最新状态：isLocked / projectId / mutation 等
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [isLocked, projectId, deleteItemMutation.isPending],
  );

  const defaultColDef = useMemo<ColDef<BomItem>>(
    () => ({
      sortable: true,
      resizable: true,
      filter: true,
    }),
    [],
  );

  const getRowId = useCallback((params: GetRowIdParams<BomItem>) => String(params.data.id), []);

  const rowClassRules = useMemo<RowClassRules<BomItem>>(
    () => ({
      'bom-row-shortage': (params) => !!params.data?.is_shortage,
    }),
    [],
  );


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

  const statusBadge = projectStatusBadge(project);
  const deleteProjectDescription = isConsumed
    ? '该工程已扣减库存，删除不会自动返还库存，建议先撤销扣减。删除后将移除该工程的 BOM 行；物料库中的物料会保留。此操作不可恢复。'
    : '将移除该工程的 BOM 行；物料库中的物料会保留。此操作不可恢复。';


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
          {!isConsumed && (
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
          {project.has_board_model ? (
            <Button icon={<CompassOutlined />} onClick={() => setViewer3dOpen(true)}>
              3D 预览
            </Button>
          ) : (
            <Tooltip title="该工程没有可用的 PCB 数据（需导入含 PCB 的 KiCad / Eagle / Altium / 嘉立创工程）">
              <span>
                <Button icon={<CompassOutlined />} disabled>
                  3D 预览
                </Button>
              </span>
            </Tooltip>
          )}
          <Button disabled={!items.length}
              icon={<InboxOutlined />}
              onClick={() => setLibraryItems(items)}
            >
              BOM 导入物料库 ({formatCount(project.part_count)})
          </Button>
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
          message={`缺料 ${formatCount(project.shortage_count)} 行：库存不足；可到物料库查看，装配扣减时会校验库存。`}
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
      </div>

      {items.length === 0 ? (
        <div className="panel bom-empty">
          <Empty description="该工程还没有 BOM 行" />
        </div>
      ) : (
        <div className="bom-grid-panel">
          <div className="bom-grid-wrap ag-theme-quartz">
            <AgGridReact<BomItem>
              ref={gridRef}
              rowData={items}
              columnDefs={columnDefs}
              defaultColDef={defaultColDef}
              getRowId={getRowId}
              rowClassRules={rowClassRules}
              animateRows={false}
              ensureDomOrder
              suppressCellFocus
              enableCellTextSelection
              suppressContextMenu
              preventDefaultOnContextMenu
              onCellContextMenu={handleCellContextMenu}
              theme="legacy"
              headerHeight={38}
              rowHeight={42}
            />
          </div>
        </div>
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
                  : '后端未返回缺料明细，请到物料库核对库存。'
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
      <Modal
        open={viewer3dOpen}
        title={`PCB 3D 预览 · ${project.name}`}
        width="min(1100px, 92vw)"
        style={{ maxWidth: '92vw' }}
        footer={null}
        destroyOnHidden
        onCancel={() => setViewer3dOpen(false)}
      >
        {viewer3dOpen && (
          <Suspense fallback={<Spin />}>
            <Board3DViewer projectId={projectId} />
          </Suspense>
        )}
      </Modal>
      <AddToLibraryModal
        open={!!libraryItems}
        projectId={projectId}
        items={libraryItems ?? []}
        onClose={() => setLibraryItems(undefined)}
        onDone={() => setLibraryItems(undefined)}
      />

      {contextMenu && (
        <div
          className="bom-context-menu"
          style={{ left: contextMenu.x, top: contextMenu.y }}
          role="menu"
          onMouseDown={(event) => event.stopPropagation()}
        >
          <button
            type="button"
            role="menuitem"
            onClick={() =>
              void handleContextMenuCopy(contextMenu.value, '已复制单元格内容')
            }
          >
            复制单元格
          </button>
          <button
            type="button"
            role="menuitem"
            onClick={() =>
              void handleContextMenuCopy(
                bomRowToTsv(contextMenu.row),
                '已复制整行（制表符分隔，可直接粘贴到 Excel）',
              )
            }
          >
            复制整行
          </button>
          <button
            type="button"
            role="menuitem"
            onClick={() =>
              void handleContextMenuCopy(contextMenu.row.designators || '', '已复制位号')
            }
          >
            复制位号
          </button>
        </div>
      )}
    </div>
  );
}
