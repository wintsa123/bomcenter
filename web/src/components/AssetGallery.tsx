import PcbInspector from './PcbInspector';
import { useMemo, useState } from 'react';
import { Image } from 'antd';
import { DownloadOutlined } from '@ant-design/icons';
import { projectAssetUrl } from '../api/client';
import FullToggle from './FullToggle';
import type { BomItem, ProjectAssetMeta } from '../api/types';

/** 资产类型顺序：原理图 → PCB → 面板 → 其他（未知类型排在最后）。 */
const KIND_ORDER = ['schematic', 'pcb', 'panel', 'other'] as const;

const KIND_LABELS: Record<string, string> = {
  schematic: '原理图',
  pcb: 'PCB',
  panel: '面板',
  other: '其他',
};

/** 资产类型中文标签（未知类型原样展示）。 */
export function assetKindLabel(kind: string | null | undefined): string {
  const key = (kind ?? '').trim();
  if (!key) return '其他';
  return KIND_LABELS[key] ?? key;
}

/** 资产类型标签颜色（与 AntD Tag 的 color 对应）。 */
export function assetKindColor(kind: string | null | undefined): string {
  switch ((kind ?? '').trim()) {
    case 'schematic':
      return 'blue';
    case 'pcb':
      return 'green';
    case 'panel':
      return 'purple';
    default:
      return 'default';
  }
}

/** 字节数格式化为 B / KB / MB（1 位小数）。 */
export function formatAssetBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB'];
  const exponent = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** exponent;
  const rounded = exponent === 0 || value >= 10 ? Math.round(value) : Number(value.toFixed(1));
  return `${rounded} ${units[exponent]}`;
}

/** 图片尺寸文本：`宽 × 高`；未知尺寸返回空串。 */
export function formatAssetDimension(
  width: number | null | undefined,
  height: number | null | undefined,
): string {
  if (!width || !height || width <= 0 || height <= 0) return '';
  return `${width} × ${height}`;
}

/** 资产副标题（尺寸 · 大小）。 */
export function formatAssetMeta(
  width: number | null | undefined,
  height: number | null | undefined,
  byteSize: number | null | undefined,
): string {
  return [formatAssetDimension(width, height), formatAssetBytes(byteSize)]
    .filter((part) => part !== '')
    .join(' · ');
}

export interface AssetGalleryProps {
  interactive?: boolean;
  items: BomItem[];
  projectId: number;
  assets: ProjectAssetMeta[];
}

interface AssetGroup {
  kind: string;
  label: string;
  assets: ProjectAssetMeta[];
}

/**
 * 工程图片资产画廊：按 kind 分组展示原理图 / PCB 等预览图。
 * - 每张卡片显示缩略图、名称、尺寸与大小；
 * - 点击缩略图用 AntD Image.PreviewGroup 全屏放大（支持缩放/旋转）；
 * - 每张卡片提供下载链接；
 * - assets 为空时返回 null，由调用方决定是否展示空状态说明。
 */
export default function AssetGallery({ projectId, assets, interactive, items }: AssetGalleryProps) {
  const [expanded,setExpanded] = useState(false);
  const [selected, setSelected] = useState<ProjectAssetMeta>();
  const groups = useMemo<AssetGroup[]>(() => {
    const map = new Map<string, ProjectAssetMeta[]>();
    for (const asset of assets) {
      const kind = (asset.kind ?? '').trim() || 'other';
      const list = map.get(kind);
      if (list) list.push(asset);
      else map.set(kind, [asset]);
    }
    const ordered: AssetGroup[] = [];
    for (const kind of KIND_ORDER) {
      const list = map.get(kind);
      if (list && list.length > 0) {
        ordered.push({ kind, label: assetKindLabel(kind), assets: list });
        map.delete(kind);
      }
    }
    // 未知 kind 保持首次出现的顺序排在最后。
    for (const [kind, list] of map) {
      if (list.length > 0) ordered.push({ kind, label: assetKindLabel(kind), assets: list });
    }
    return ordered;
  }, [assets]);

  if (assets.length === 0) return null;

  return (
    <div className="asset-gallery">
      {selected && <PcbInspector items={items} projectId={projectId} asset={selected} onClose={() => setSelected(undefined)} />}
      {groups.map((group) => (
        <div className="asset-group" key={group.kind}>
          <div className="asset-group-head">
            <span className="asset-group-title">{group.label}</span>
            <span className="asset-group-count">{group.assets.length} 张</span>
          </div>
          <Image.PreviewGroup preview={{
            rootClassName:expanded ? 'drawing-full' : 'drawing-window',
            onVisibleChange:open=>{if(!open) setExpanded(false);},
            toolbarRender:toolbar=><><div className="drawing-toggle"><FullToggle iconOnly full={expanded} toggle={()=>setExpanded(!expanded)} /></div>{toolbar}</>,
          }}>
            <div className="asset-grid">
              {group.assets.map((asset) => {
                const inspect = interactive && asset.kind === 'pcb';
                const url = `${projectAssetUrl(projectId, asset.id)}?v=${asset.byte_size}`;
                const name = asset.name || `${assetKindLabel(asset.kind)} #${asset.id}`;
                const meta = formatAssetMeta(asset.width, asset.height, asset.byte_size);
                return (
                  <div className="asset-card" key={asset.id}>
                    <div className="asset-thumb">
                      {inspect ? <button type="button" className="pcb-thumb" aria-label={`查看布线 ${name}`} onClick={() => setSelected(asset)}>
                        <img src={url} alt={name} loading="lazy" />
                        <span>查看布线</span>
                      </button> : <Image
                        src={url}
                        alt={name}
                        loading="lazy"
                        rootClassName="asset-image"
                      />}
                    </div>
                    <div className="asset-meta">
                      <div className="asset-name" title={name}>
                        {name}
                      </div>
                      {meta && <div className="asset-sub">{meta}</div>}
                      <a
                        className="asset-download"
                        href={url}
                        download={name}
                        onClick={(event) => event.stopPropagation()}
                      >
                        <DownloadOutlined /> 下载
                      </a>
                    </div>
                  </div>
                );
              })}
            </div>
          </Image.PreviewGroup>
        </div>
      ))}
    </div>
  );
}
