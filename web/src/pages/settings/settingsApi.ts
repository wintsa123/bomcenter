// 设置页的 API 封装与请求体类型（与后端 api_types.rs 的 CategoryCreate/Patch、
// AttributeCreate/Patch 对应；web/src/api/types.ts 未包含这些 Input 类型，故在页面内声明）。
import { apiDelete, apiGet, apiPatch, apiPost } from '../../api/client';
import type { AttributeDef, Category } from '../../api/types';

export interface CategoryCreateBody {
  name: string;
  sort_order?: number | null;
}

export interface CategoryPatchBody {
  name?: string;
  sort_order?: number | null;
}

export interface AttributeCreateBody {
  label: string;
  key?: string | null;
  data_type?: string | null;
  unit?: string | null;
  sort_order?: number | null;
  filterable?: boolean | null;
}

export interface AttributePatchBody {
  label?: string;
  data_type?: string | null;
  unit?: string | null;
  sort_order?: number | null;
  filterable?: boolean | null;
}

export const settingsApi = {
  listCategories: () => apiGet<Category[]>('categories'),
  createCategory: (body: CategoryCreateBody) => apiPost<Category>('categories', body),
  updateCategory: (id: number, body: CategoryPatchBody) =>
    apiPatch<Category>(`categories/${id}`, body),
  deleteCategory: (id: number) => apiDelete<void>(`categories/${id}`),

  listAttributes: () => apiGet<AttributeDef[]>('attributes'),
  createAttribute: (body: AttributeCreateBody) => apiPost<AttributeDef>('attributes', body),
  updateAttribute: (id: number, body: AttributePatchBody) =>
    apiPatch<AttributeDef>(`attributes/${id}`, body),
  deleteAttribute: (id: number) => apiDelete<void>(`attributes/${id}`),
};

/** AntD Form.validateFields 的拒绝对象（含 errorFields），用于与接口错误区分。 */
export function isFormValidationError(error: unknown): boolean {
  return typeof error === 'object' && error !== null && 'errorFields' in error;
}
