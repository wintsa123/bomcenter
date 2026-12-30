// TanStack Query 共享 hooks：统一 query key 与缓存时长。
import { useQuery } from '@tanstack/react-query';
import { apiGet } from '../api/client';
import type { AttributeDef, Category } from '../api/types';

/** GET /api/categories → Category[]（表单的分类下拉、分类计数）。 */
export function useCategoriesQuery(enabled = true) {
  return useQuery<Category[]>({
    queryKey: ['categories'],
    queryFn: () => apiGet<Category[]>('categories'),
    enabled,
    staleTime: 30_000,
  });
}

/** GET /api/attributes → AttributeDef[]（物料表单的属性编辑、属性顺序）。 */
export function useAttributeDefsQuery(enabled = true) {
  return useQuery<AttributeDef[]>({
    queryKey: ['attributes'],
    queryFn: () => apiGet<AttributeDef[]>('attributes'),
    enabled,
    staleTime: 30_000,
  });
}
