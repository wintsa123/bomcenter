import { Alert, Button, Empty, Image, InputNumber, Select, Space, Tag } from 'antd';
import { LoadingOutlined } from '@ant-design/icons';
import { previewAssetUrl } from '../../api/client';
import type { ColumnMapping, MappingKey, PreviewResponse } from '../../api/types';
import {
  assetKindColor,
  assetKindLabel,
  formatAssetMeta,
} from '../AssetGallery';
import ImportMappingPanel from './ImportMappingPanel';
import ImportProjectSettings from './ImportProjectSettings';
import type { ImportProjectSettingsProps } from './ImportProjectSettings';
import { ImportJlcItemsTable, ImportTablePreview } from './ImportPreviewTables';
import ImportWarnings from './ImportWarnings';
import { detectedFormatLabel, isTablePreview } from './importFormat';

export interface ImportPreviewFormProps {
  sheet: string | null;
  /** 0 基表头行索引（界面显示为 headerRow + 1）。 */
  headerRow: number;
  mapping: ColumnMapping;
  attributeColumns: number[];
  /** 正在刷新预览（防抖等待或请求进行中）。 */
  refreshing: boolean;
  /** 切换工作表/表头行后重新获取建议映射中（此时禁用映射选择）。 */
  resetting: boolean;
  onSheetChange: (sheet: string) => void;
  /** 传入 0 基表头行索引。 */
  onHeaderRowChange: (headerRow: number) => void;
  onMappingChange: (key: MappingKey, column: number | null) => void;
  onAttributeColumnsChange: (columns: number[]) => void;
}

export interface ImportPreviewStepProps {
  library: boolean;
  preview: PreviewResponse;
  form: ImportPreviewFormProps;
  project: Omit<ImportProjectSettingsProps, 'disabled'>;
  submitting: boolean;
  /** 非 null 时禁用“开始导入”并展示原因。 */
  submitBlockedReason: string | null;
  onBack: () => void;
  onSubmit: () => void;
}

/** 第二步：预览与确认（统计、提示、映射/属性列、预览表格、工程设置）。 */
export default function ImportPreviewStep({
  library,
  preview,
  form,
  project,
  submitting,
  submitBlockedReason,
  onBack,
  onSubmit,
}: ImportPreviewStepProps) {
  const isTable = isTablePreview(preview);
  const tableEmpty = isTable && (preview.headers.length === 0 || preview.preview_rows.length === 0);
  const jlcItems = preview.items ?? [];
  const jlcEmpty = !isTable && jlcItems.length === 0;
  const stats = preview.stats;
  const sheetOptions = preview.sheets.map((name) => ({ value: name, label: name }));
  const assets = preview.assets ?? [];

  return (
    <div className="import-preview-step">
      <div className="import-preview-head">
        <Space size={12} wrap>
          <Tag color={isTable ? 'blue' : 'purple'}>{isTable ? '表格 BOM' : '工程 / EDA 文件'}</Tag>
          <span>识别格式：{preview.detected_format ? detectedFormatLabel(preview.detected_format) : '未知'}</span>
          {!library && preview.has_board_model && (
            <Tag color="green" title="导入后可在工程详情页查看 PCB 3D 预览">
              可查看 3D
            </Tag>
          )}
          <span>原始文件：{preview.original_name || '—'}</span>
        </Space>
        {form.refreshing && (
          <span className="import-refreshing">
            <LoadingOutlined spin /> 正在刷新预览…
          </span>
        )}
      </div>

      <div className="stat-grid import-stat-grid">
        <div className="stat-card">
          <div className="stat-label">BOM 行数</div>
          <div className="stat-value">{stats.row_count}</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">分组</div>
          <div className="stat-value">{stats.groups}</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">位号数</div>
          <div className="stat-value">{stats.designator_count}</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">总数量</div>
          <div className="stat-value">{stats.total_qty}</div>
        </div>
      </div>

      <ImportWarnings warnings={preview.warnings} />

      {!library && assets.length > 0 && (
        <div className="import-assets">
          <div className="import-section-title">
            原理图 / PCB 预览
            <span className="import-hint-inline">
              共 {assets.length} 张，点击图片可放大；导入后会保存到工程
            </span>
          </div>
          <Image.PreviewGroup>
            <div className="import-asset-grid">
              {assets.map((asset) => {
                const url = previewAssetUrl(preview.token, asset.key);
                const name = asset.name || `${assetKindLabel(asset.kind)} #${asset.key}`;
                const meta = formatAssetMeta(asset.width, asset.height, asset.byte_size);
                return (
                  <div className="import-asset-card" key={asset.key}>
                    <div className="import-asset-thumb">
                      <Image src={url} alt={name} loading="lazy" />
                    </div>
                    <div className="import-asset-meta">
                      <Tag color={assetKindColor(asset.kind)}>
                        {assetKindLabel(asset.kind)}
                      </Tag>
                      <span className="import-asset-name" title={name}>
                        {name}
                      </span>
                    </div>
                    {meta && <div className="import-asset-sub">{meta}</div>}
                  </div>
                );
              })}
            </div>
          </Image.PreviewGroup>
        </div>
      )}

      {isTable ? (
        <>
          <div className="import-table-toolbar">
            {preview.sheets.length > 0 && (
              <div className="import-toolbar-item">
                <span className="import-toolbar-label">工作表</span>
                <Select<string>
                  value={form.sheet ?? preview.sheet ?? undefined}
                  options={sheetOptions}
                  onChange={form.onSheetChange}
                  placeholder="选择工作表"
                  style={{ minWidth: 200 }}
                  disabled={submitting}
                  showSearch
                  optionFilterProp="label"
                />
              </div>
            )}
            <div className="import-toolbar-item">
              <span className="import-toolbar-label">表头行</span>
              <InputNumber
                min={1}
                precision={0}
                value={form.headerRow + 1}
                onChange={(value) => {
                  if (typeof value === 'number' && Number.isFinite(value)) {
                    const next = Math.max(1, Math.floor(value)) - 1;
                    form.onHeaderRowChange(next);
                  }
                }}
                disabled={submitting}
                style={{ width: 110 }}
              />
              <span className="import-hint">第几行是表头（从 1 开始）；修改后会按新表头重新识别列映射</span>
            </div>
          </div>

          {tableEmpty ? (
            <Empty
              className="import-empty"
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description={
                <span>
                  未识别到有效的表头或数据行
                  <br />
                  <span className="muted">
                    请切换工作表 / 调整表头行，或返回上一步重新选择文件。
                  </span>
                </span>
              }
            >
              <Button onClick={onBack} disabled={submitting}>
                重新选择文件
              </Button>
            </Empty>
          ) : (
            <>
              <ImportMappingPanel
                headers={preview.headers}
                mapping={form.mapping}
                attributeColumns={form.attributeColumns}
                disabled={form.resetting || submitting}
                onMappingChange={form.onMappingChange}
                onAttributeColumnsChange={form.onAttributeColumnsChange}
              />
              <ImportTablePreview rows={preview.preview_rows} />
            </>
          )}
        </>
      ) : (
        <>
          <Alert
            style={{ marginBottom: 12 }}
            type="info"
            showIcon
            message="已自动解析为分组后的 BOM 行"
            description="已从工程文件提取 BOM，无需手动映射字段。"
          />
          {jlcEmpty ? (
            <Empty
              className="import-empty"
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description={
                <span>
                  未从该文件中解析到 BOM 行
                  <br />
                  <span className="muted">请返回上一步重新选择文件。</span>
                </span>
              }
            >
              <Button onClick={onBack} disabled={submitting}>
                重新选择文件
              </Button>
            </Empty>
          ) : (
            <ImportJlcItemsTable rows={jlcItems} />
          )}
        </>
      )}

      {library ? (
        <Alert type={project.submitError ? 'error' : 'info'} showIcon
          message={project.submitError || '下一步填写套数或单项实物数量。只导入 BOM，不创建工程。'} />
      ) : <ImportProjectSettings {...project} disabled={submitting} />}

      <div className="import-footer">
        <Button onClick={onBack} disabled={submitting}>
          上一步
        </Button>
        <div className="import-footer-right">
          {!submitting && submitBlockedReason && (
            <span className="import-footer-hint">{submitBlockedReason}</span>
          )}
          <Button
            type="primary"
            loading={submitting}
            disabled={submitting || submitBlockedReason !== null}
            onClick={onSubmit}
          >
            {library ? '填写入库数量' : '开始导入'}
          </Button>
        </div>
      </div>
    </div>
  );
}
