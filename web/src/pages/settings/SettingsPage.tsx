import PartResources from '../../components/PartResources';
import { AccountForm } from '../../components/Account';
import { useEffect, useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import {
  Alert,
  App as AntApp,
  Button,
  Descriptions,
  Empty,
  Input,
  Popconfirm,
  Select,
  Space,
  Spin,
  Switch,
  Tabs,
  Tag,
  Typography,
} from 'antd';
import {
  ApiOutlined,
  CopyOutlined,
  DatabaseOutlined,
  EyeInvisibleOutlined,
  EyeOutlined,
  FolderOutlined,
  KeyOutlined,
  ReloadOutlined,
  SettingOutlined,
  TagOutlined,
} from '@ant-design/icons';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiPost, apiGet, errorMessage, mcpEndpointUrl } from '../../api/client';
import type {
  FacetsResponse,
  McpInfoResponse, PartListResponse, ProjectSummary, ProjectDetail,
  SettingsResponse,
} from '../../api/types';
import { formatCount } from '../../components/partUtils';
import AttributesPanel from './AttributesPanel';
import CategoriesPanel from './CategoriesPanel';
import {
  fetchMcpInfo,
  fetchSettings,
  patchSettings,
  rotateMcpToken,
} from './settingsApi';
import './settings.css';

const { Title } = Typography;

// ---------------------------------------------------------------------------
// 复制工具
// ---------------------------------------------------------------------------

/** 优先用 navigator.clipboard.writeText，非安全上下文（如局域网 http）回退到 execCommand。 */
async function writeClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // 忽略并尝试回退方案
  }
  try {
    const textarea = document.createElement('textarea');
    textarea.value = text;
    textarea.setAttribute('readonly', '');
    textarea.style.position = 'fixed';
    textarea.style.top = '-1000px';
    textarea.style.opacity = '0';
    document.body.appendChild(textarea);
    textarea.select();
    const ok = document.execCommand('copy');
    textarea.remove();
    return ok;
  } catch {
    return false;
  }
}

/** 返回一个复制函数：复制成功/失败都用 message 提示。 */
function useCopy(): (text: string, label?: string) => Promise<void> {
  const { message } = AntApp.useApp();
  return async (text: string, label = '已复制') => {
    const ok = await writeClipboard(text);
    if (ok) message.success(label);
    else message.error('复制失败，请手动选中文本复制');
  };
}

// ---------------------------------------------------------------------------
// 代码样例渲染
// ---------------------------------------------------------------------------

interface CodeSampleProps {
  title: ReactNode;
  hint?: ReactNode;
  code: string;
  /** 长文本（如 Prompt 模板）允许自动换行，避免横向滚动。 */
  wrap?: boolean;
}

function CodeSample({ title, hint, code, wrap = false }: CodeSampleProps) {
  const copy = useCopy();
  return (
    <div className="settings-sample">
      <div className="settings-sample-head">
        <div className="settings-sample-titles">
          <div className="settings-sample-title">{title}</div>
          {hint && <div className="settings-sample-hint">{hint}</div>}
        </div>
        <Button
          size="small"
          icon={<CopyOutlined />}
          onClick={() => {
            void copy(code, '已复制到剪贴板');
          }}
        >
          复制
        </Button>
      </div>
      <pre className={wrap ? 'settings-code is-wrap' : 'settings-code'}>
        <code>{code}</code>
      </pre>
    </div>
  );
}

// ---------------------------------------------------------------------------
// MCP 样例内容
// ---------------------------------------------------------------------------

const MCP_PROMPT_TEMPLATE =
  '你是我的硬件设计助手，可以调用 bomcenter MCP 工具：先用 search_parts 查现有库存，按现有库存 stock_qty 优先选料；新方案用 check_bom 校验是否够用；缺料用 find_alternatives 找库存可替代型号；最后用 save_bom 把新 BOM 保存为工程（不会扣库存）。设计时优先使用库存充足、已有工程在用的物料，避免重复购买元器件。';

interface McpSampleSet {
  mcpServersJson: string;
  claudeCode: string;
  codexToml: string;
  curlInitialize: string;
  curlToolsList: string;
  curlSearchParts: string;
  curlCheckBom: string;
}

/** 构造一条 curl JSON-RPC 请求（-d 的 JSON 用单引号包裹，内容为紧凑 JSON）。 */
function curlCall(endpoint: string, token: string, payload: unknown): string {
  return [
    `curl -sS -X POST "${endpoint}" \\`,
    '  -H "Content-Type: application/json" \\',
    '  -H "Accept: application/json, text/event-stream" \\',
    `  -H "Authorization: Bearer ${token}" \\`,
    `  -d '${JSON.stringify(payload)}'`,
  ].join('\n');
}

function buildMcpSamples(
  endpoint: string,
  token: string,
  protocolVersion: string,
): McpSampleSet {
  const mcpServersJson = JSON.stringify(
    {
      mcpServers: {
        bomcenter: {
          type: 'http',
          url: endpoint,
          headers: { Authorization: `Bearer ${token}` },
        },
      },
    },
    null,
    2,
  );
  const claudeCode = `claude mcp add --transport http bomcenter ${endpoint} --header "Authorization: Bearer ${token}"`;
  const codexToml = [
    '[mcp_servers.bomcenter]',
    `url = "${endpoint}"`,
    `http_headers = { Authorization = "Bearer ${token}" }`,
  ].join('\n');
  const curlInitialize = curlCall(endpoint, token, {
    jsonrpc: '2.0',
    id: 1,
    method: 'initialize',
    params: {
      protocolVersion,
      capabilities: {},
      clientInfo: { name: 'bomcenter-curl', version: '1.0.0' },
    },
  });
  const curlToolsList = curlCall(endpoint, token, {
    jsonrpc: '2.0',
    id: 2,
    method: 'tools/list',
  });
  const curlSearchParts = curlCall(endpoint, token, {
    jsonrpc: '2.0',
    id: 3,
    method: 'tools/call',
    params: {
      name: 'search_parts',
      arguments: { q: '100nF 0402', in_stock_only: true, limit: 5 },
    },
  });
  const curlCheckBom = curlCall(endpoint, token, {
    jsonrpc: '2.0',
    id: 4,
    method: 'tools/call',
    params: {
      name: 'check_bom',
      arguments: {
        items: [{ value: '100nF', package: '0402', qty: 10, designators: 'C1,C2' }],
        allow_alternatives: true,
      },
    },
  });
  return {
    mcpServersJson,
    claudeCode,
    codexToml,
    curlInitialize,
    curlToolsList,
    curlSearchParts,
    curlCheckBom,
  };
}

// ---------------------------------------------------------------------------
// 常规
// ---------------------------------------------------------------------------

function GeneralPanel({ onOpenMcp }: { onOpenMcp: () => void }) {
  const { message } = AntApp.useApp();
  const queryClient = useQueryClient();
  const settingsQuery = useQuery<SettingsResponse>({
    queryKey: ['settings'],
    queryFn: fetchSettings,
  });
  const settings = settingsQuery.data;
  const [siteName, setSiteName] = useState('');

  useEffect(() => {
    setSiteName(settings?.site_name ?? '');
  }, [settings?.site_name]);

  const saveMutation = useMutation<SettingsResponse, unknown, string>({
    mutationFn: (name) => patchSettings({ site_name: name }),
    onSuccess: (saved) => {
      // 直接写回缓存，让顶栏与浏览器标题立即同步
      queryClient.setQueryData(['settings'], saved);
      void queryClient.invalidateQueries({ queryKey: ['settings'] });
      message.success('站点名称已保存');
    },
    onError: (error) => {
      message.error(errorMessage(error));
    },
  });

  const trimmed = siteName.trim();
  const currentName = (settings?.site_name ?? '').trim();
  const canSave =
    settings != null && trimmed !== '' && trimmed !== currentName && !saveMutation.isPending;

  const handleSave = () => {
    if (trimmed === '') {
      message.warning('请输入站点名称');
      return;
    }
    if (trimmed === currentName) {
      message.info('站点名称没有变化');
      return;
    }
    saveMutation.mutate(trimmed);
  };

  return (
    <div className="settings-panel-inner">
      {settingsQuery.isError && (
        <Alert
          className="settings-alert"
          type="error"
          showIcon
          message="设置加载失败"
          description={errorMessage(settingsQuery.error)}
          action={
            <Button size="small" onClick={() => void settingsQuery.refetch()}>
              重试
            </Button>
          }
        />
      )}

      <div className="settings-panel-desc">
        站点名称显示在页面顶栏与浏览器标签标题，保存后立即生效。MCP 开关、访问令牌与给 AI 的接入样例在「MCP
        接入」中管理。
      </div>

      {settingsQuery.isLoading && !settings ? (
        <div className="settings-loading">
          <Spin />
        </div>
      ) : (
        <>
          <div className="settings-section settings-section-first">
            <div className="settings-section-title">站点信息</div>
            <div className="settings-field">
              <label className="settings-field-label" htmlFor="settings-site-name">
                站点名称
              </label>
              <Space.Compact className="settings-site-name-row">
                <Input
                  id="settings-site-name"
                  value={siteName}
                  maxLength={40}
                  showCount
                  allowClear
                  placeholder="如：BOM 配件库"
                  onChange={(event) => setSiteName(event.target.value)}
                  onPressEnter={handleSave}
                  disabled={saveMutation.isPending}
                />
                <Button
                  type="primary"
                  loading={saveMutation.isPending}
                  disabled={!canSave}
                  onClick={handleSave}
                >
                  保存
                </Button>
              </Space.Compact>
              <div className="settings-field-hint">
                1–40 个字符；保存后顶栏与浏览器标题同步更新。
              </div>
            </div>
          </div>

          {settings && (
            <div className="settings-section">
              <div className="settings-section-title">运行信息</div>
              <Descriptions
                className="settings-descriptions"
                size="small"
                bordered
                column={1}
                items={[
                  {
                    key: 'version',
                    label: '版本',
                    children: <Tag color="blue">{settings.version || '—'}</Tag>,
                  },
                  {
                    key: 'mcp',
                    label: 'MCP 服务',
                    children: (
                      <Space wrap size={8}>
                        <Tag color={settings.mcp_enabled ? 'green' : 'default'}>
                          {settings.mcp_enabled ? '已开启' : '已关闭'}
                        </Tag>
                        <Button size="small" type="link" onClick={onOpenMcp}>
                          前往 MCP 接入
                        </Button>
                      </Space>
                    ),
                  },
                  {
                    key: 'endpoint',
                    label: 'MCP 端点路径',
                    children: (
                      <code className="settings-key">{settings.mcp_endpoint || '/mcp'}</code>
                    ),
                  },
                ]}
              />
            </div>
          )}
        </>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// MCP 接入
// ---------------------------------------------------------------------------

function McpPanel() {
  const { message } = AntApp.useApp();
  const queryClient = useQueryClient();
  const copy = useCopy();

  const settingsQuery = useQuery<SettingsResponse>({
    queryKey: ['settings'],
    queryFn: fetchSettings,
  });
  const infoQuery = useQuery<McpInfoResponse>({
    queryKey: ['mcp-info'],
    queryFn: fetchMcpInfo,
  });
  const settings = settingsQuery.data;
  const info = infoQuery.data;
  const [showToken, setShowToken] = useState(false);

  const toggleMutation = useMutation<SettingsResponse, unknown, boolean>({
    mutationFn: (enabled) => patchSettings({ mcp_enabled: enabled }),
    onSuccess: (saved, enabled) => {
      queryClient.setQueryData(['settings'], saved);
      void queryClient.invalidateQueries({ queryKey: ['settings'] });
      void queryClient.invalidateQueries({ queryKey: ['mcp-info'] });
      message.success(enabled ? 'MCP 服务已开启' : 'MCP 服务已关闭');
    },
    onError: (error) => {
      message.error(errorMessage(error));
    },
  });

  const rotateMutation = useMutation<SettingsResponse, unknown, void>({
    mutationFn: () => rotateMcpToken(),
    onSuccess: (saved) => {
      queryClient.setQueryData(['settings'], saved);
      void queryClient.invalidateQueries({ queryKey: ['settings'] });
      void queryClient.invalidateQueries({ queryKey: ['mcp-info'] });
      setShowToken(true);
      message.success({
        content: '已生成新的 MCP 令牌：请复制保存，旧令牌立即失效',
        duration: 5,
      });
    },
    onError: (error) => {
      message.error(errorMessage(error));
    },
  });

  const endpoint = mcpEndpointUrl();
  const token = settings?.mcp_token ?? '';
  const tokenForSamples = token || '<token>';
  const protocolVersion = info?.protocol_version || '2025-03-26';
  const samples = useMemo(
    () => buildMcpSamples(endpoint, tokenForSamples, protocolVersion),
    [endpoint, tokenForSamples, protocolVersion],
  );

  const mcpEnabled = settings?.mcp_enabled === true;
  const maskedToken = token ? `${token.slice(0, 8)}${'•'.repeat(16)}` : '';
  const tokenText = token ? (showToken ? token : maskedToken) : '尚未生成';

  return (
    <div className="settings-panel-inner">
      <div className="settings-panel-head">
        <div className="settings-panel-desc">
          外部 AI（Claude Code / Codex / Cursor / Cline 等）可通过 MCP 端点查询物料与库存、校验
          BOM，并把新 BOM 保存为工程。MCP 只读查询与保存工程，不会扣库存、不会创建物料。
        </div>
        <Space size={8} className="settings-switch-wrap">
          <span className="settings-switch-label">MCP 服务</span>
          {settings ? (
            <Switch
              checked={mcpEnabled}
              loading={toggleMutation.isPending}
              onChange={(checked) => toggleMutation.mutate(checked)}
            />
          ) : (
            <Spin size="small" />
          )}
          <Tag color={mcpEnabled ? 'green' : 'default'}>{mcpEnabled ? '已开启' : '已关闭'}</Tag>
        </Space>
      </div>

      {settingsQuery.isError && (
        <Alert
          className="settings-alert"
          type="error"
          showIcon
          message="设置加载失败"
          description={errorMessage(settingsQuery.error)}
          action={
            <Button size="small" onClick={() => void settingsQuery.refetch()}>
              重试
            </Button>
          }
        />
      )}

      {settings && !mcpEnabled && (
        <Alert
          className="settings-alert"
          type="warning"
          showIcon
          message="MCP 服务已关闭，外部 AI 无法访问"
          description="打开右上角「MCP 服务」开关后，外部 AI 才能通过端点调用下方工具；已生成的令牌不会因关闭而失效。"
        />
      )}

      {settingsQuery.isLoading && !settings ? (
        <div className="settings-loading">
          <Spin />
        </div>
      ) : settings ? (
        <>
          <section className="settings-section settings-section-first">
            <div className="settings-section-title">访问令牌</div>
            <div className="settings-code-row">
              <span
                className={
                  token ? 'settings-token-display' : 'settings-token-display is-empty'
                }
              >
                {tokenText}
              </span>
            </div>
            <div className="settings-token-actions">
              {token ? (
                <Space wrap size={8}>
                  <Button
                    size="small"
                    icon={showToken ? <EyeInvisibleOutlined /> : <EyeOutlined />}
                    onClick={() => setShowToken((prev) => !prev)}
                  >
                    {showToken ? '隐藏' : '显示'}
                  </Button>
                  <Button
                    size="small"
                    icon={<CopyOutlined />}
                    onClick={() => {
                      void copy(token, '令牌已复制');
                    }}
                  >
                    复制
                  </Button>
                  <Popconfirm
                    title="重新生成访问令牌？"
                    description="旧令牌会立即失效，已配置的 AI 客户端需要更新令牌才能继续访问。"
                    okText="重新生成"
                    cancelText="取消"
                    okButtonProps={{ danger: true }}
                    onConfirm={() => rotateMutation.mutate()}
                  >
                    <Button
                      size="small"
                      danger
                      icon={<ReloadOutlined />}
                      loading={rotateMutation.isPending}
                    >
                      重新生成
                    </Button>
                  </Popconfirm>
                </Space>
              ) : (
                <Space wrap size={8}>
                  <Popconfirm
                    title="生成 MCP 访问令牌？"
                    description="生成后请立即复制保存；令牌等同于访问凭证，请勿公开分享。"
                    okText="生成令牌"
                    cancelText="取消"
                    onConfirm={() => rotateMutation.mutate()}
                  >
                    <Button
                      size="small"
                      type="primary"
                      icon={<KeyOutlined />}
                      loading={rotateMutation.isPending}
                    >
                      生成令牌
                    </Button>
                  </Popconfirm>
                  <span className="settings-field-hint">尚未生成，生成后外部 AI 才能访问 MCP。</span>
                </Space>
              )}
            </div>
            <div className="settings-field-hint settings-token-hint">
              请求头可使用 <code>Authorization: Bearer &lt;token&gt;</code> 或{' '}
              <code>X-API-Key: &lt;token&gt;</code>。令牌默认打码显示，点击「显示」查看完整值。
            </div>
          </section>

          <section className="settings-section">
            <div className="settings-section-title">服务端点</div>
            <div className="settings-endpoint-row">
              <code className="settings-endpoint">{endpoint}</code>
              <Button
                size="small"
                icon={<CopyOutlined />}
                onClick={() => {
                  void copy(endpoint, '端点地址已复制');
                }}
              >
                复制
              </Button>
            </div>
            {infoQuery.isError ? (
              <Alert
                className="settings-alert"
                type="warning"
                showIcon
                message="MCP 服务信息加载失败"
                description={errorMessage(infoQuery.error)}
                action={
                  <Button size="small" onClick={() => void infoQuery.refetch()}>
                    重试
                  </Button>
                }
              />
            ) : info ? (
              <Descriptions
                className="settings-descriptions"
                size="small"
                bordered
                column={{ xs: 1, sm: 2, md: 3 }}
                items={[
                  {
                    key: 'protocol',
                    label: '协议版本',
                    children: (
                      <code className="settings-key">{info.protocol_version || '—'}</code>
                    ),
                  },
                  {
                    key: 'server',
                    label: '服务名 / 版本',
                    children: `${info.server_name || '—'} ${info.server_version || ''}`.trim(),
                  },
                  {
                    key: 'path',
                    label: '端点路径',
                    children: (
                      <code className="settings-key">
                        {info.endpoint_path || settings.mcp_endpoint || '/mcp'}
                      </code>
                    ),
                  },
                ]}
              />
            ) : (
              <div className="settings-inline-loading">
                <Spin size="small" /> 正在读取 MCP 服务信息…
              </div>
            )}
          </section>
        </>
      ) : null}

      <section className="settings-section">
        <div className="settings-section-title">客户端接入样例</div>
        <div className="settings-hint">
          把下面的配置复制到 AI 客户端即可接入；令牌未生成时样例里是{' '}
          <code>&lt;token&gt;</code> 占位，请先生成令牌再替换。
        </div>
        <CodeSample
          title="通用 mcpServers JSON（Claude Desktop / Cursor / Cline 等）"
          hint="适用于支持 Streamable HTTP MCP 的客户端"
          code={samples.mcpServersJson}
        />
        <CodeSample
          title="Claude Code CLI"
          hint="在终端执行以下命令"
          code={samples.claudeCode}
        />
        <CodeSample
          title="Codex CLI（~/.codex/config.toml）"
          hint="写入 ~/.codex/config.toml"
          code={samples.codexToml}
        />
        <CodeSample title="curl / JSON-RPC：initialize" code={samples.curlInitialize} />
        <CodeSample title="curl / JSON-RPC：tools/list" code={samples.curlToolsList} />
        <CodeSample
          title="curl / JSON-RPC：tools/call — search_parts"
          hint="按关键词查询库存物料（q / category / manufacturer / package / attrs / in_stock_only / limit / sort）"
          code={samples.curlSearchParts}
        />
        <CodeSample
          title="curl / JSON-RPC：tools/call — check_bom"
          hint="校验新方案 BOM 是否够用（items 数组 + allow_alternatives）"
          code={samples.curlCheckBom}
        />
        <CodeSample
          title="给 AI 的 Prompt 模板"
          hint="可直接粘贴到对话开头"
          code={MCP_PROMPT_TEMPLATE}
          wrap
        />
      </section>

      <section className="settings-section">
        <div className="settings-section-title">
          工具清单
          {info && <span className="settings-section-count">{info.tools.length} 个工具</span>}
        </div>
        {infoQuery.isLoading && !info ? (
          <div className="settings-inline-loading">
            <Spin size="small" /> 正在读取工具清单…
          </div>
        ) : info && info.tools.length > 0 ? (
          <div className="settings-tool-list">
            {info.tools.map((tool) => (
              <div className="settings-tool" key={tool.name}>
                <div className="settings-tool-head">
                  <code className="settings-tool-name">{tool.name}</code>
                  <Tag color={tool.readOnly ? 'blue' : 'orange'}>
                    {tool.readOnly ? '只读' : '可写'}
                  </Tag>
                </div>
                <div className="settings-tool-desc">{tool.description || '—'}</div>
                <details className="settings-tool-schema">
                  <summary>inputSchema</summary>
                  <pre className="settings-code">
                    <code>{JSON.stringify(tool.inputSchema ?? {}, null, 2)}</code>
                  </pre>
                </details>
              </div>
            ))}
          </div>
        ) : (
          <Empty
            image={Empty.PRESENTED_IMAGE_SIMPLE}
            description={
              infoQuery.isError ? '工具清单加载失败，请稍后重试' : '暂无工具信息'
            }
          />
        )}
      </section>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 库存规则
// ---------------------------------------------------------------------------

interface RuleCard {
  key: string;
  title: string;
  code?: string;
  desc: string;
}

const STOCK_RULES: RuleCard[] = [
  {
    key: 'stock',
    title: '现有库存',
    code: 'stock_qty',
    desc: '手头实物的数量。可在物料库调整（设置绝对值或增减），每次变更都会写一条库存流水。',
  },
  {
    key: 'consume',
    title: '装配扣减',
    desc: '在工程详情点击「装配扣减库存」：按 BOM 全部行从现有库存扣除并写 consume 流水。扣减后 BOM 锁定，可随时「撤销扣减」恢复库存（写 unconsume 流水）。库存不足时默认拒绝并列出缺口，可选择强制扣减（允许负库存）。',
  },
  {
    key: 'shortage',
    title: '缺料判定',
    desc: '每个工程单独核对现有库存。同一物料在本工程内的用量合计超过库存时，才显示缺料。装配扣减时若现有库存不足以覆盖需求，返回缺料明细，默认不扣减。',
  },
];

function StockRulesPanel() {
  const facetsQuery = useQuery<FacetsResponse>({
    queryKey: ['facets'],
    queryFn: () => apiGet<FacetsResponse>('facets'),
  });
  const stats = facetsQuery.data?.stats;

  return (
    <div className="settings-panel-inner">
      <div className="settings-panel-desc">
        库存 = 现有库存（手头实物数量）。装配扣减会真正从现有库存扣除并写流水，可撤销。
      </div>

      {facetsQuery.isError && (
        <Alert
          className="settings-alert"
          type="warning"
          showIcon
          message="库存统计加载失败"
          description={errorMessage(facetsQuery.error)}
          action={
            <Button size="small" onClick={() => void facetsQuery.refetch()}>
              重试
            </Button>
          }
        />
      )}

      {stats && (
        <div className="settings-stock-stats">
          <div className="settings-stat">
            <span className="k">物料总数</span>
            <span className="v">{formatCount(stats.parts)}</span>
          </div>
          <div className="settings-stat">
            <span className="k">工程总数</span>
            <span className="v">{formatCount(stats.projects)}</span>
          </div>
          <div className="settings-stat">
            <span className="k">现有库存合计</span>
            <span className="v">{formatCount(stats.total_stock)}</span>
          </div>
          <div className="settings-stat">
            <span className="k">低库存物料</span>
            <span className="v is-warn">{formatCount(stats.low_stock_parts)}</span>
          </div>
        </div>
      )}

      <div className="settings-rules-grid">
        {STOCK_RULES.map((rule) => (
          <div className="settings-rule-card" key={rule.key}>
            <div className="settings-rule-title">
              {rule.title}
              {rule.code && <code className="settings-rule-code">{rule.code}</code>}
            </div>
            <div className="settings-rule-desc">{rule.desc}</div>
          </div>
        ))}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 设置页
// ---------------------------------------------------------------------------

function CachePanel({ models = false }: { models?: boolean }) {
  const kind = models ? '模型' : '图片';
  const endpoint = models ? 'model-cache' : 'image-cache';
  const [days, setDays] = useState(30);
  const { message } = AntApp.useApp();
  const client = useQueryClient();
  const clear = useMutation({
    mutationFn: (older_than_days: number) =>
      apiPost<{ removed: number }>(`settings/${endpoint}/clear`, { older_than_days }),
    onSuccess: ({ removed }) => {
      if (!models) client.removeQueries({ queryKey: ['part-image'] });
      message.success(`已清除 ${removed} ${models ? "个模型" : "张图片"}`);
    },
    onError: error => message.error(errorMessage(error)),
  });
  return (
    <div className="settings-panel-inner">
      <div className="settings-section-title">{models ? '3D 模型缓存' : '物料图片缓存'}</div>
      {models ? <p>清除服务器下载的嘉立创 OBJ 和 KiCad STEP 模型。下次打开 3D 预览时会按需重新下载，不影响工程内嵌或手动上传的 STEP 和物料图片。</p> : <p>自动抓取的图片长期保存在服务器。清除后，下次查看时会按需重新抓取。手动上传的图片和工程图不受影响。</p>}
      <Space wrap>
        <Select aria-label="缓存时间范围" style={{ width: 170 }} value={days} onChange={setDays}
          disabled={clear.isPending} options={[7, 30, 90, 180, 365, 0].map(value => ({
            value, label: value ? `${value} 天前抓取的${kind}` : `全部抓取的${kind}`,
          }))} />
        <Popconfirm title={days ? `清除 ${days} 天前抓取的${kind}？` : `清除全部抓取的${kind}？`}
          okText="确认清除" cancelText="取消" onConfirm={() => clear.mutate(days)}>
          <Button danger loading={clear.isPending}>{models ? '清除模型缓存' : '清除缓存'}</Button>
        </Popconfirm>
      </Space>
    </div>
  );
}

function ResourceSettings() {
  const [project,setProject]=useState(0);
  const [query,setQuery]=useState('');
  const [id,setId]=useState<number>();
  const projects=useQuery({queryKey:['projects'],queryFn:()=>apiGet<ProjectSummary[]>('projects')});
  const detail=useQuery({queryKey:['project',project],enabled:!!project,queryFn:()=>apiGet<ProjectDetail>(`projects/${project}`)});
  const library=useQuery({queryKey:['parts','resource',query],enabled:!project,
    queryFn:()=>apiGet<PartListResponse>('parts',{include_unavailable:true,q:query,page_size:100,sort:query?'relevance':'updated_at'})});
  const options=project ? detail.data?.items.map(row=>({value:row.part_id,label:[row.designators,row.part.mpn,row.part.value,row.part.package].filter(Boolean).join(' · ')}))
    : library.data?.items.map(p=>({value:p.id,label:[p.mpn,p.value,p.package,p.supplier_part].filter(Boolean).join(' · ')}));
  const current=project?detail:library;
  return <div className="settings-panel-inner">
    <div className="settings-section-title">元器件匹配</div>
    <p>选择物料库或工程中的元件，查看匹配依据、纠正料号或上传单颗元件的 STEP 模型。同一物料的图片与模型会随之更新。</p>
    <Space wrap>
      <Select aria-label="物料来源" style={{width:220}} value={project} onChange={v=>{setProject(v);setId(undefined);setQuery('')}}
        options={[{value:0,label:'物料库'},...(projects.data??[]).map(p=>({value:p.id,label:p.name}))]} />
      <Select key={project} showSearch allowClear aria-label="匹配物料" placeholder="搜索型号、封装或料号" style={{width:'min(380px,72vw)'}}
        loading={current.isFetching} value={id} onChange={setId} onSearch={project?undefined:setQuery} filterOption={!!project} optionFilterProp="label"
        options={Array.from(new Map(options?.map(o=>[o.value,o])).values())}/>
    </Space>
    {current.error && <Alert type="error" message={errorMessage(current.error)} />}
    {id && <div style={{marginTop:18,maxWidth:600}}><PartResources id={id} key={id}/></div>}
  </div>;
}

export default function SettingsPage() {
  const [activeKey, setActiveKey] = useState('general');

  return (
    <>
      <div className="page-head">
        <div>
          <Title level={2} className="page-title">
            设置
          </Title>
          <div className="page-subtitle">
            站点名称、MCP 接入（给外部 AI 的接入样例与工具清单）、库存规则说明，以及物料分类与自定义属性管理。
          </div>
        </div>
      </div>

      <div className="panel settings-panel">
        <Tabs
          className="settings-tabs"
          activeKey={activeKey}
          onChange={setActiveKey}
          animated={false}
          items={useMemo(() => [
            {
              key: 'general',
              label: (
                <span>
                  <SettingOutlined /> 常规
                </span>
              ),
              children: <GeneralPanel onOpenMcp={() => setActiveKey('mcp')} />,
            },
            {
              key: 'account',
              label: '账号',
              children: <div className="settings-panel-inner"><AccountForm /></div>,
            },
            {
              key: 'resources', label: '元器件匹配', children: <ResourceSettings />,
            },
            {
              key: 'cache',
              label: '缓存',
              children: <><CachePanel /><CachePanel models /></>,
            },
            {
              key: 'mcp',
              label: (
                <span>
                  <ApiOutlined /> MCP 接入
                </span>
              ),
              children: <McpPanel />,
            },
            {
              key: 'stock',
              label: (
                <span>
                  <DatabaseOutlined /> 库存规则
                </span>
              ),
              children: <StockRulesPanel />,
            },
            {
              key: 'categories',
              label: (
                <span>
                  <FolderOutlined /> 分类
                </span>
              ),
              children: <CategoriesPanel />,
            },
            {
              key: 'attributes',
              label: (
                <span>
                  <TagOutlined /> 属性
                </span>
              ),
              children: <AttributesPanel />,
            },
          ], [])}
        />
      </div>
    </>
  );
}
