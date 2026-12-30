import { useEffect, useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import { Alert, Button, Drawer, Empty, Spin, Tag, Typography } from 'antd';
import { EditOutlined, SwapOutlined } from '@ant-design/icons';
import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import { apiGet, errorMessage } from '../api/client';
import type { AttributeDef, Part, StockMovementsResponse } from '../api/types';
import {
  displayAttrValue,
  formatDateTime,
  formatCount,
  formatSigned,
  movementKindColor,
  movementKindLabel,
  orderPartAttributes,
  stockBadgeText,
  stockStatus,
  stockStatusLabel,
} from './partUtils';
import StockAdjustModal from './StockAdjustModal';
import './bom-ui.css';
// 库存概览 / 库存流水 / 卡片样式都在 parts.css（工程 BOM 页也会打开本抽屉，显式引入避免依赖页面加载顺序）。
import '../pages/parts/parts.css';

export interface PartDrawerProps {
  open: boolean;
  /** 当前展示的物料（列表行或刚保存的结果）；为空时显示空态。 */
  part: Part | null;
  attributeDefs?: AttributeDef[];
  onClose: () => void;
  onEdit: (part: Part) => void;
}

/** 库存流水每次拉取的条数（后端 limit 1..200，默认 50）。 */
const MOVEMENT_LIMIT = 20;

function datasheetHref(url: string): string {
  return /^https?:\/\//i.test(url) ? url : `https://${url}`;
}

/** 监听视口宽度，让抽屉在窄屏不溢出。 */
function useViewportWidth(): number {
  const [width, setWidth] = useState<number>(() =>
    typeof window === 'undefined' ? 1280 : window.innerWidth,
  );
  useEffect(() => {
    const handleResize = () => setWidth(window.innerWidth);
    window.addEventListener('resize', handleResize);
    return () => window.removeEventListener('resize', handleResize);
  }, []);
  return width;
}

export default function PartDrawer({ open, part, attributeDefs, onClose, onEdit }: PartDrawerProps) {
  const partId = part?.id;
  const viewportWidth = useViewportWidth();
  const [adjustOpen, setAdjustOpen] = useState(false);

  // 懒加载最新详情；列表中的 part 作为 initialData，打开时仍会拉取一次（staleTime: 0）
  const detailQuery = useQuery<Part>({
    queryKey: ['part', partId],
    queryFn: () => apiGet<Part>(`parts/${partId}`),
    enabled: open && partId != null,
    initialData: part ?? undefined,
    staleTime: 0,
  });

  // 库存流水（新的在前）
  const movementsQuery = useQuery<StockMovementsResponse>({
    queryKey: ['stock-movements', partId],
    queryFn: () =>
      apiGet<StockMovementsResponse>(`parts/${partId}/stock-movements`, { limit: MOVEMENT_LIMIT }),
    enabled: open && partId != null,
    staleTime: 0,
  });

  // 切换物料时关闭库存弹窗
  useEffect(() => {
    setAdjustOpen(false);
  }, [partId]);

  const current = detailQuery.data ?? part;
  const attributes = useMemo(
    () => orderPartAttributes(current?.attributes ?? [], attributeDefs),
    [current, attributeDefs],
  );
  const usage = current?.usage ?? [];
  const movements = movementsQuery.data?.items ?? [];
  const status = current
    ? stockStatus({ stock_qty: current.stock_qty, available_qty: current.available_qty })
    : 'ok';
  // 窄屏取视口宽度，宽屏固定 600
  const drawerWidth = Math.min(600, Math.max(280, viewportWidth));

  const kvRows: Array<{ label: string; value: ReactNode }> = current
    ? [
        { label: '分类', value: current.category_name || '—' },
        { label: '数值 / 型号', value: current.value || '—' },
        { label: '封装', value: current.package || '—' },
        {
          label: '厂家型号',
          value: current.mpn ? <span className="mono">{current.mpn}</span> : '—',
        },
        { label: '品牌 / 厂家', value: current.manufacturer || '—' },
        { label: '供应商', value: current.supplier || '—' },
        {
          label: '立创料号',
          value: current.supplier_part ? (
            <Typography.Text code copyable={{ text: current.supplier_part, tooltips: ['复制料号', '已复制'] }}>
              {current.supplier_part}
            </Typography.Text>
          ) : (
            '—'
          ),
        },
        {
          label: '数据手册',
          value: current.datasheet_url ? (
            <a href={datasheetHref(current.datasheet_url)} target="_blank" rel="noreferrer">
              {current.datasheet_url}
            </a>
          ) : (
            '—'
          ),
        },
        { label: '创建时间', value: formatDateTime(current.created_at) },
        { label: '更新时间', value: formatDateTime(current.updated_at) },
      ]
    : [];

  return (
    <>
      <Drawer
        open={open}
        onClose={onClose}
        width={drawerWidth}
        rootClassName="part-drawer"
        title={
          <div className="part-drawer-title">
            <span>物料详情</span>
            {detailQuery.isFetching && <Spin size="small" />}
          </div>
        }
        footer={
          <div className="part-drawer-footer">
            <Button onClick={onClose}>关闭</Button>
            <Button
              type="primary"
              icon={<EditOutlined />}
              disabled={!current}
              onClick={() => current && onEdit(current)}
            >
              编辑物料
            </Button>
          </div>
        }
      >
        {!current ? (
          <Empty description="暂无物料信息" />
        ) : (
          <div className="part-drawer-body">
            {detailQuery.isError && (
              <Alert
                type="error"
                showIcon
                message="刷新物料详情失败，当前显示的是列表中的数据"
                description={errorMessage(detailQuery.error)}
              />
            )}

            <div className="part-drawer-hero">
              <div className="part-drawer-value">{current.value || '（无型号）'}</div>
              <div className="part-drawer-tags">
                <Tag color="blue">{current.category_name || '未分类'}</Tag>
                {current.package && <Tag>{current.package}</Tag>}
                {current.manufacturer && <Tag>{current.manufacturer}</Tag>}
                {usage.length > 0 ? (
                  <Tag color="green">用于 {usage.length} 个工程</Tag>
                ) : (
                  <Tag>未使用</Tag>
                )}
              </div>
              {current.description && (
                <div className="part-drawer-desc">{current.description}</div>
              )}
            </div>

            {/* 库存概览 */}
            <div className="part-drawer-section">
              <div className="part-drawer-section-title">
                <span>库存</span>
                <span className="muted">（可用 = 现有 − 已占用）</span>
                <span className="part-drawer-section-action">
                  <Button size="small" icon={<SwapOutlined />} onClick={() => setAdjustOpen(true)}>
                    调整库存
                  </Button>
                </span>
              </div>
              <div className="stock-overview">
                <div className="stock-overview-cell">
                  <div className="stock-overview-label">现有</div>
                  <div className="stock-overview-value">{formatCount(current.stock_qty)}</div>
                </div>
                <div className="stock-overview-cell">
                  <div className="stock-overview-label">已占用</div>
                  <div className="stock-overview-value">{formatCount(current.reserved_qty)}</div>
                </div>
                <div className={`stock-overview-cell stock-tone-${status}`}>
                  <div className="stock-overview-label">可用</div>
                  <div className="stock-overview-value">{formatCount(current.available_qty)}</div>
                </div>
              </div>
              <div className="stock-overview-foot">
                <span className={`stock-badge stock-badge-${status}`}>{stockBadgeText(current)}</span>
                <span className="muted stock-overview-note">{stockStatusLabel(status)}</span>
              </div>
            </div>

            <div className="part-drawer-section">
              <div className="part-drawer-section-title">基本信息</div>
              <div className="kv-list">
                {kvRows.map((row) => (
                  <div className="kv-row" key={row.label}>
                    <span className="kv-k">{row.label}</span>
                    <span className="kv-v">{row.value}</span>
                  </div>
                ))}
              </div>
            </div>

            <div className="part-drawer-section">
              <div className="part-drawer-section-title">
                属性 <span className="muted">（{attributes.length}）</span>
              </div>
              {attributes.length === 0 ? (
                <div className="part-drawer-empty-note">暂无属性</div>
              ) : (
                <div className="attr-list">
                  {attributes.map((attr) => (
                    <div className="attr-item" key={`${attr.attribute_id}-${attr.key}`}>
                      <span className="attr-item-label">
                        {attr.label}
                        {attr.unit ? `（${attr.unit}）` : ''}
                      </span>
                      <span className="attr-item-value">{displayAttrValue(attr)}</span>
                    </div>
                  ))}
                </div>
              )}
            </div>

            {/* 库存流水 */}
            <div className="part-drawer-section">
              <div className="part-drawer-section-title">
                <span>库存流水</span>
                <span className="muted">（最近 {MOVEMENT_LIMIT} 条）</span>
                {movementsQuery.isFetching && <Spin size="small" />}
              </div>
              {movementsQuery.isError ? (
                <Alert
                  type="error"
                  showIcon
                  message="库存流水加载失败"
                  description={errorMessage(movementsQuery.error)}
                  action={
                    <Button size="small" onClick={() => movementsQuery.refetch()}>
                      重试
                    </Button>
                  }
                />
              ) : movements.length === 0 ? (
                <div className="part-drawer-empty-note">
                  {movementsQuery.isLoading ? '加载中…' : '暂无库存流水'}
                </div>
              ) : (
                <div className="movement-list">
                  {movements.map((movement) => (
                    <div className="movement-row" key={movement.id}>
                      <div className="movement-row-main">
                        <Tag color={movementKindColor(movement.kind)} className="movement-kind">
                          {movementKindLabel(movement.kind)}
                        </Tag>
                        <span
                          className={`movement-delta${
                            movement.delta > 0 ? ' is-in' : movement.delta < 0 ? ' is-out' : ''
                          }`}
                        >
                          {formatSigned(movement.delta)}
                        </span>
                        <span className="movement-time muted">
                          {formatDateTime(movement.created_at)}
                        </span>
                      </div>
                      <div className="movement-row-sub">
                        {movement.project_id != null ? (
                          <Link
                            to={`/projects/${movement.project_id}`}
                            className="movement-project"
                            onClick={onClose}
                          >
                            {movement.project_name || `工程 #${movement.project_id}`}
                          </Link>
                        ) : null}
                        {movement.note ? (
                          <span className="movement-note">
                            {movement.project_id != null ? ` · ${movement.note}` : movement.note}
                          </span>
                        ) : null}
                        {movement.project_id == null && !movement.note ? (
                          <span className="muted">—</span>
                        ) : null}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>

            <div className="part-drawer-section">
              <div className="part-drawer-section-title">
                使用情况 <span className="muted">（{usage.length} 个工程）</span>
              </div>
              {usage.length === 0 ? (
                <div className="part-drawer-empty-note">尚未被任何工程使用</div>
              ) : (
                <div className="usage-list">
                  {usage.map((item) => (
                    <div className="usage-row" key={item.project_id}>
                      <div className="usage-row-main">
                        <span className="usage-row-title">
                          <Link
                            to={`/projects/${item.project_id}`}
                            className="usage-row-link"
                            onClick={onClose}
                          >
                            {item.project_name}
                          </Link>
                          {item.project_status === 'draft' && (
                            <Tag color="gold" className="usage-row-mark">
                              草稿
                            </Tag>
                          )}
                          {item.consumed && (
                            <Tag color="blue" className="usage-row-mark">
                              已扣减
                            </Tag>
                          )}
                        </span>
                        <span className="usage-row-qty">数量 {item.qty}</span>
                      </div>
                      <div className="usage-row-designators muted">
                        位号：{item.designators || '—'}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}
      </Drawer>

      <StockAdjustModal
        open={adjustOpen && current != null}
        part={current ?? null}
        onCancel={() => setAdjustOpen(false)}
      />
    </>
  );
}
