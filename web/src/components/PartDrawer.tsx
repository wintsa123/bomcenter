import { useMemo } from 'react';
import type { ReactNode } from 'react';
import { Alert, Button, Drawer, Empty, Spin, Tag, Typography } from 'antd';
import { EditOutlined } from '@ant-design/icons';
import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import { apiGet, errorMessage } from '../api/client';
import type { AttributeDef, Part } from '../api/types';
import {
  displayAttrValue,
  formatDateTime,
  orderPartAttributes,
} from './partUtils';
import './bom-ui.css';

export interface PartDrawerProps {
  open: boolean;
  /** 当前展示的物料（列表行或刚保存的结果）；为空时显示空态。 */
  part: Part | null;
  attributeDefs?: AttributeDef[];
  onClose: () => void;
  onEdit: (part: Part) => void;
}

function datasheetHref(url: string): string {
  return /^https?:\/\//i.test(url) ? url : `https://${url}`;
}

export default function PartDrawer({ open, part, attributeDefs, onClose, onEdit }: PartDrawerProps) {
  const partId = part?.id;

  // 懒加载最新详情；列表中的 part 作为 initialData，打开时仍会拉取一次（staleTime: 0）
  const detailQuery = useQuery<Part>({
    queryKey: ['part', partId],
    queryFn: () => apiGet<Part>(`parts/${partId}`),
    enabled: open && partId != null,
    initialData: part ?? undefined,
    staleTime: 0,
  });

  const current = detailQuery.data ?? part;
  const attributes = useMemo(
    () => orderPartAttributes(current?.attributes ?? [], attributeDefs),
    [current, attributeDefs],
  );
  const usage = current?.usage ?? [];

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
    <Drawer
      open={open}
      onClose={onClose}
      width={600}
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
                      <Link
                        to={`/projects/${item.project_id}`}
                        className="usage-row-link"
                        onClick={onClose}
                      >
                        {item.project_name}
                      </Link>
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
  );
}
