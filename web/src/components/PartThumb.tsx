import { useEffect, useState } from 'react';
import { PictureOutlined } from '@ant-design/icons';
import { apiUrl } from '../api/client';
// 缩略图/占位样式在 parts.css（PartDrawer 与物料库页面都会引入，这里显式引入保证独立可用）。
import '../pages/parts/parts.css';

export interface PartThumbProps {
  /** 物料 ID，用于拼接 GET /api/parts/{id}/image。 */
  partId: number;
  /** 图片替代文本（无障碍）。 */
  alt?: string;
  /** 追加到外层容器的类名（用于控制尺寸，如 part-card-thumb / part-drawer-thumb）。 */
  className?: string;
  /** 图片版本号：上传新图片后递增可使浏览器重新请求（以 ?v= 查询参数打破缓存）。 */
  version?: number | string;
}

/**
 * 物料图片缩略图：
 * - 懒加载 GET /api/parts/{id}/image；
 * - 加载失败（404 / 无图 / 网络错误）时显示浅灰占位图，避免破图；
 * - partId 或 version 变化时重新尝试加载。
 */
export default function PartThumb({ partId, alt, className, version }: PartThumbProps) {
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    setFailed(false);
  }, [partId, version]);

  const versionText = version === undefined || version === null ? '' : String(version);
  const versionQuery = versionText ? `?v=${encodeURIComponent(versionText)}` : '';
  const src = `${apiUrl(`parts/${partId}/image`)}${versionQuery}`;
  const rootClass = `part-thumb${className ? ` ${className}` : ''}`;

  if (failed) {
    return (
      <span className={`${rootClass} is-fallback`} role="img" aria-label={alt || '暂无图片'}>
        <PictureOutlined className="part-thumb-fallback-icon" />
        <span className="part-thumb-fallback-text">暂无图片</span>
      </span>
    );
  }

  return (
    <span className={rootClass}>
      <img
        className="part-thumb-img"
        loading="lazy"
        src={src}
        alt={alt ?? ''}
        onError={() => setFailed(true)}
      />
    </span>
  );
}
