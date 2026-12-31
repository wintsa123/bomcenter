import type { ApiErrorPayload } from './types';

export class ApiRequestError extends Error {
  code: string;
  status: number;
  details?: unknown;

  constructor(message: string, code: string, status: number, details?: unknown) {
    super(message);
    this.name = 'ApiRequestError';
    this.code = code;
    this.status = status;
    this.details = details;
  }
}

/** 基于 document.baseURI 生成 API 地址，支持部署在任意子路径下。 */
export function apiUrl(path: string): string {
  const clean = path.replace(/^\/+/, '');
  return new URL(`api/${clean}`, document.baseURI).toString();
}

function buildQuery(params?: Record<string, unknown>): string {
  if (!params) return '';
  const usp = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === null || value === '') continue;
    if (Array.isArray(value)) {
      for (const v of value) {
        if (v !== undefined && v !== null && v !== '') usp.append(key, String(v));
      }
    } else if (typeof value === 'boolean') {
      if (value) usp.append(key, 'true');
    } else {
      usp.append(key, String(value));
    }
  }
  const s = usp.toString();
  return s ? `?${s}` : '';
}

async function parseError(res: Response): Promise<never> {
  let message = `请求失败（HTTP ${res.status}）`;
  let code = 'HTTP_ERROR';
  let details: unknown;
  try {
    const data = (await res.json()) as { error?: ApiErrorPayload } | ApiErrorPayload;
    const payload = 'error' in data && data.error ? data.error : (data as ApiErrorPayload);
    if (payload?.message) message = payload.message;
    if (payload?.code) code = payload.code;
    details = payload?.details;
  } catch {
    // 非 JSON 响应，保留默认消息
  }
  throw new ApiRequestError(message, code, res.status, details);
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  let res: Response;
  try {
    res = await fetch(apiUrl(path), {
      credentials: 'same-origin',
      ...init,
    });
  } catch (e) {
    throw new ApiRequestError('无法连接服务，请确认服务已启动', 'NETWORK_ERROR', 0, e);
  }
  if (res.status === 401 && !path.startsWith("auth/")) window.location.reload();
  if (!res.ok) await parseError(res);
  if (res.status === 204) return undefined as T;
  const text = await res.text();
  if (!text) return undefined as T;
  try {
    return JSON.parse(text) as T;
  } catch {
    throw new ApiRequestError('服务返回了无法解析的数据', 'INVALID_RESPONSE', res.status);
  }
}

export function apiGet<T>(path: string, params?: Record<string, unknown>): Promise<T> {
  return request<T>(`${path}${buildQuery(params)}`, { method: 'GET' });
}

export function apiPost<T>(path: string, body?: unknown): Promise<T> {
  return request<T>(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
}

export function apiPatch<T>(path: string, body: unknown): Promise<T> {
  return request<T>(path, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
}

export function apiPut<T>(path: string, body: unknown): Promise<T> {
  return request<T>(path, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
}

export function apiDelete<T = void>(path: string, params?: Record<string, unknown>): Promise<T> {
  return request<T>(`${path}${buildQuery(params)}`, { method: 'DELETE' });
}

export function apiUpload<T>(
  path: string,
  form: FormData,
  method: 'POST' | 'PUT' = 'POST',
): Promise<T> {
  return request<T>(path, { method, body: form });
}

export function errorMessage(e: unknown): string {
  if (e instanceof ApiRequestError) return e.message;
  if (e instanceof Error) return e.message;
  return '操作失败';
}

export function errorCode(e: unknown): string {
  return e instanceof ApiRequestError ? e.code : '';
}

/** 工程图片资产地址（图片字节，带正确 Content-Type）。 */
export function projectAssetUrl(projectId: number, assetId: number): string {
  return apiUrl(`projects/${projectId}/assets/${assetId}`);
}

/** 导入暂存阶段的图片资产地址（导入向导预览用）。 */
export function previewAssetUrl(token: string, key: string): string {
  return apiUrl(`import/preview-asset/${encodeURIComponent(token)}/${encodeURIComponent(key)}`);
}

/** MCP 端点绝对地址（与站点同源同前缀）。 */
export function mcpEndpointUrl(): string {
  return new URL('mcp', document.baseURI).toString();
}
