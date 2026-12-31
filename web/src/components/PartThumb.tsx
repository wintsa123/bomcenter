import { useEffect, useRef, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { apiUrl } from '../api/client';
import '../pages/parts/parts.css';

interface PartThumbProps {
  partId: number;
  alt: string;
  className?: string;
}

/** 同一物料的卡片和抽屉共享图片，短暂缓存无图结果，避免翻页反复请求。 */
export default function PartThumb({ partId, alt, className }: PartThumbProps) {
  const root = useRef<HTMLSpanElement>(null);
  const [visible, setVisible] = useState(false);
  const [loaded, setLoaded] = useState('');
  const [src, setSrc] = useState('');
  useEffect(() => {
    if (!root.current || visible) return;
    const observer = new IntersectionObserver(([entry]) => {
      if (entry.isIntersecting) setVisible(true);
    }, { rootMargin: '160px' });
    observer.observe(root.current);
    return () => observer.disconnect();
  }, [visible]);

  const { data } = useQuery({
    queryKey: ['part-image', partId],
    enabled: visible,
    queryFn: async ({ signal }) => {
      const res = await fetch(apiUrl(`parts/${partId}/image`), { signal, cache: 'no-cache' });
      if (res.status === 404) return null;
      if (!res.ok) throw new Error('图片加载失败');
      return res.blob();
    },
    staleTime: query => query.state.data ? 30 * 60_000 : 60_000,
    gcTime: 5 * 60_000,
    retry: false,
  });

  useEffect(() => {
    setLoaded('');
    if (!data) { setSrc(''); return; }
    const url = URL.createObjectURL(data);
    setSrc(url);
    return () => URL.revokeObjectURL(url);
  }, [data]);

  return (
    <span ref={root} className={`part-thumb ${className ?? ''}`} title={alt}>
      {(!src || loaded !== src) && <span className="part-thumb-fallback-text">{alt}</span>}
      {src && <img className="part-thumb-img" alt={alt} src={src}
        style={{ visibility: loaded === src ? 'visible' : 'hidden' }}
        onLoad={() => setLoaded(src)} onError={() => setLoaded('')} />}
    </span>
  );
}
