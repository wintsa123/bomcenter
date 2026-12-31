import { useCallback, useEffect, useRef, useState } from 'react';
import { App as AntApp, Button, Modal, Result, Steps } from 'antd';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import {
  apiGet,
  apiPost,
  apiUpload,
  errorCode,
  errorMessage,
} from '../../api/client';
import type {
  ColumnMapping,
  ImportCommitRequest,
  ImportCommitResponse,
  ImportMode,
  ImportWarning,
  MappingKey,
  PreviewResponse,
  ProjectSummary,
} from '../../api/types';
import AddToLibraryModal from '../AddToLibraryModal';
import type { PreviewRow } from '../../api/types';
import ImportWarnings from './ImportWarnings';
import ImportDoneStep from './ImportDoneStep';
import ImportPreviewStep from './ImportPreviewStep';
import type { ImportPreviewFormProps } from './ImportPreviewStep';
import ImportUploadStep from './ImportUploadStep';
import {
  MAX_IMPORT_BYTES,
  existingProjectIdFromError,
  findProjectByName,
  formatBytes,
  isPreviewRowListEmpty,
  mappingForCommit,
  normalizeAttributeColumns,
  normalizeMapping,
} from './importFormat';
import './import.css';

export interface ImportModalProps {
  open: boolean;
  library?: boolean;
  defaultProjectId?: number;
  onClose: () => void;
  onDone: (projectId?: number) => void;
}

interface LibraryResult {
  added: number;
  skipped: number;
  total_qty: number;
  warnings: ImportWarning[];
}

type WizardStep = 'upload' | 'preview' | 'done';

const STEP_INDEX: Record<WizardStep, number> = { upload: 0, preview: 1, done: 2 };

interface PreviewRefreshPayload {
  sheet: string | null;
  /** 0 基表头行索引。 */
  header_row: number;
  /** null 表示让后端重新建议映射。 */
  mapping: ColumnMapping | null;
  /** null 表示让后端重新建议属性列。 */
  attribute_columns: number[] | null;
}

interface PreviewRefreshOptions {
  /** 防抖毫秒数；0 表示立即请求。 */
  delay: number;
  /** 是否同时重置本地映射/属性列（切换工作表或表头行时）。 */
  resetMapping: boolean;
  /** 请求失败时回滚本地状态（仅该请求仍是最新请求时调用）。 */
  onError?: () => void;
}

export default function ImportModal({
  open,
  library = false,
  defaultProjectId,
  onClose,
  onDone,
}: ImportModalProps) {
  const { message } = AntApp.useApp();
  const queryClient = useQueryClient();

  // —— 向导步骤与预览 ——
  const [batch, setBatch] = useState<{ rows: PreviewRow[]; body: ImportCommitRequest }>();
  const [step, setStep] = useState<WizardStep>('upload');
  const [preview, setPreview] = useState<PreviewResponse | null>(null);
  const [uploading, setUploading] = useState(false);
  const [uploadError, setUploadError] = useState<string | null>(null);
  // 当前预览表单状态（与服务端返回同步；用户修改后立即更新本地）。
  const [sheet, setSheet] = useState<string | null>(null);
  const [headerRow, setHeaderRow] = useState(0);
  const [mapping, setMapping] = useState<ColumnMapping>({});
  const [attributeColumns, setAttributeColumns] = useState<number[]>([]);
  const [refreshing, setRefreshing] = useState(false);
  const [resetting, setResetting] = useState(false);
  // —— 工程设置 ——
  const [mode, setMode] = useState<ImportMode>('create');
  const [targetProjectId, setTargetProjectId] = useState<number | null>(null);
  const [projectName, setProjectName] = useState('');
  const [description, setDescription] = useState('');
  const [existingProjectId, setExistingProjectId] = useState<number | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  // —— 结果 ——
  const [result, setResult] = useState<ImportCommitResponse | LibraryResult | null>(null);
  // 变化时重建上传控件，清空其内部文件列表。
  const [uploadKey, setUploadKey] = useState(0);
  // 每次重置递增，用于让“默认目标工程”的 effect 重新运行。
  const [resetEpoch, setResetEpoch] = useState(0);

  const uploadSeqRef = useRef(0);
  const previewSeqRef = useRef(0);
  const refreshTimerRef = useRef<number | null>(null);
  const defaultAppliedRef = useRef(false);

  const clearRefreshTimer = useCallback(() => {
    if (refreshTimerRef.current !== null) {
      window.clearTimeout(refreshTimerRef.current);
      refreshTimerRef.current = null;
    }
  }, []);

  /** 把向导恢复到初始状态（打开/关闭 Modal、提交后“继续导入”时调用）。 */
  const resetAll = useCallback(() => {
    clearRefreshTimer();
    uploadSeqRef.current += 1;
    previewSeqRef.current += 1;
    defaultAppliedRef.current = false;
    setStep('upload');
    setBatch(undefined);
    setPreview(null);
    setUploading(false);
    setUploadError(null);
    setSheet(null);
    setHeaderRow(0);
    setMapping({});
    setAttributeColumns([]);
    setRefreshing(false);
    setResetting(false);
    setMode('create');
    setTargetProjectId(null);
    setProjectName('');
    setDescription('');
    setExistingProjectId(null);
    setSubmitError(null);
    setSubmitting(false);
    setResult(null);
    setUploadKey((key) => key + 1);
    setResetEpoch((epoch) => epoch + 1);
  }, [clearRefreshTimer]);

  // 关闭动画期间保留当前步骤，避免闪回上传页。
  useEffect(() => {
    if (open) resetAll();
    else { clearRefreshTimer(); uploadSeqRef.current++; previewSeqRef.current++; }
  }, [open, resetAll, clearRefreshTimer]);

  // 组件卸载时清理防抖定时器。
  useEffect(() => () => clearRefreshTimer(), [clearRefreshTimer]);

  // open=false 时不发请求。
  const projectsQuery = useQuery<ProjectSummary[]>({
    queryKey: ['projects'],
    queryFn: () => apiGet<ProjectSummary[]>('projects'),
    enabled: open && !library,
  });
  const projects = projectsQuery.data ?? [];

  // 加载工程列表后应用 defaultProjectId：默认 mode='replace'，预选目标工程。
  // defaultAppliedRef 保证每个“打开/继续导入周期”只自动应用一次，不覆盖用户手动选择。
  useEffect(() => {
    if (!open) return;
    if (defaultAppliedRef.current) return;
    if (defaultProjectId === undefined) {
      defaultAppliedRef.current = true;
      return;
    }
    const list = projectsQuery.data;
    if (!list) return;
    if (list.some((project) => project.id === defaultProjectId)) {
      setMode('replace');
      setTargetProjectId(defaultProjectId);
    }
    defaultAppliedRef.current = true;
  }, [open, defaultProjectId, projectsQuery.data, resetEpoch]);

  /** 把服务端 PreviewResponse 同步到预览与表单状态（不会触发新请求）。 */
  const applyPreviewResponse = (
    res: PreviewResponse,
    options: { initial?: boolean; fallbackSheet?: string | null; fallbackHeaderRow?: number } = {},
  ) => {
    setPreview(res);
    setSheet(res.sheet ?? options.fallbackSheet ?? null);
    setHeaderRow(
      typeof res.header_row === 'number' ? res.header_row : options.fallbackHeaderRow ?? 0,
    );
    setMapping(normalizeMapping(res.mapping));
    setAttributeColumns(normalizeAttributeColumns(res.attribute_columns));
    if (options.initial) setProjectName(res.suggested_project_name ?? '');
    setRefreshing(false);
    setResetting(false);
  };

  /** 第一步：上传文件并以 multipart 请求预览。 */
  const startUpload = (file: File) => {
    if (file.size > MAX_IMPORT_BYTES) {
      const msg = `文件「${file.name}」大小为 ${formatBytes(file.size)}，超过 ${formatBytes(
        MAX_IMPORT_BYTES,
      )} 上限，请拆分或压缩后重试。`;
      setUploadError(msg);
      message.error(msg);
      return;
    }
    clearRefreshTimer();
    previewSeqRef.current += 1;
    const seq = uploadSeqRef.current + 1;
    uploadSeqRef.current = seq;
    setUploading(true);
    setUploadError(null);
    setRefreshing(false);
    setResetting(false);
    setSubmitError(null);
    setExistingProjectId(null);

    const form = new FormData();
    form.append('file', file);
    apiUpload<PreviewResponse>('import/preview', form)
      .then((res) => {
        if (seq !== uploadSeqRef.current) return;

        applyPreviewResponse(res, { initial: true });
        setStep('preview');
      })
      .catch((error: unknown) => {
        if (seq !== uploadSeqRef.current) return;
        const msg = errorMessage(error);
        setUploadError(msg);
        message.error(msg);
      })
      .finally(() => {
        if (seq === uploadSeqRef.current) setUploading(false);
      });
  };

  /**
   * 第二步：以 JSON 请求刷新预览（切换工作表/表头行/映射/属性列）。
   * 每次请求分配递增序号，只接受最新响应；防抖定时器在同一次修改中合并多次变更。
   */
  const scheduleRefresh = (payload: PreviewRefreshPayload, options: PreviewRefreshOptions) => {
    if (!preview) return;
    const token = preview.token;
    clearRefreshTimer();
    const seq = previewSeqRef.current + 1;
    previewSeqRef.current = seq;
    setRefreshing(true);
    if (options.resetMapping) setResetting(true);
    refreshTimerRef.current = window.setTimeout(() => {
      refreshTimerRef.current = null;
      apiPost<PreviewResponse>('import/preview', {
        token,
        sheet: payload.sheet,
        header_row: payload.header_row,
        mapping: payload.mapping,
        attribute_columns: payload.attribute_columns,
      })
        .then((res) => {
          if (seq !== previewSeqRef.current) return;
          applyPreviewResponse(res, {
            fallbackSheet: payload.sheet,
            fallbackHeaderRow: payload.header_row,
          });
        })
        .catch((error: unknown) => {
          if (seq !== previewSeqRef.current) return;
          setRefreshing(false);
          setResetting(false);
          options.onError?.();
          message.error(errorMessage(error));
        });
    }, options.delay);
  };

  const handleSheetChange = (nextSheet: string) => {
    if (!preview || preview.kind !== 'table') return;
    if (nextSheet === (sheet ?? preview.sheet)) return;
    const previous = { sheet, headerRow, mapping, attributeColumns };
    setSheet(nextSheet);
    setMapping({});
    setAttributeColumns([]);
    setSubmitError(null);
    setExistingProjectId(null);
    scheduleRefresh(
      { sheet: nextSheet, header_row: headerRow, mapping: null, attribute_columns: null },
      {
        delay: 0,
        resetMapping: true,
        onError: () => {
          setSheet(previous.sheet);
          setHeaderRow(previous.headerRow);
          setMapping(previous.mapping);
          setAttributeColumns(previous.attributeColumns);
        },
      },
    );
  };

  const handleHeaderRowChange = (nextHeaderRow: number) => {
    if (!preview || preview.kind !== 'table') return;
    const normalized = Math.max(0, Math.floor(nextHeaderRow));
    if (normalized === headerRow) return;
    const previous = { sheet, headerRow, mapping, attributeColumns };
    setHeaderRow(normalized);
    setMapping({});
    setAttributeColumns([]);
    setSubmitError(null);
    setExistingProjectId(null);
    scheduleRefresh(
      { sheet, header_row: normalized, mapping: null, attribute_columns: null },
      {
        delay: 350,
        resetMapping: true,
        onError: () => {
          setSheet(previous.sheet);
          setHeaderRow(previous.headerRow);
          setMapping(previous.mapping);
          setAttributeColumns(previous.attributeColumns);
        },
      },
    );
  };

  const handleMappingChange = (key: MappingKey, column: number | null) => {
    if (!preview || preview.kind !== 'table') return;
    const nextMapping: ColumnMapping = { ...mapping, [key]: column };
    setMapping(nextMapping);
    setSubmitError(null);
    setExistingProjectId(null);
    scheduleRefresh(
      {
        sheet,
        header_row: headerRow,
        mapping: mappingForCommit(nextMapping),
        attribute_columns: normalizeAttributeColumns(attributeColumns),
      },
      { delay: 300, resetMapping: false },
    );
  };

  const handleAttributeColumnsChange = (columns: number[]) => {
    if (!preview || preview.kind !== 'table') return;
    const next = normalizeAttributeColumns(columns);
    setAttributeColumns(next);
    setSubmitError(null);
    setExistingProjectId(null);
    scheduleRefresh(
      {
        sheet,
        header_row: headerRow,
        mapping: mappingForCommit(mapping),
        attribute_columns: next,
      },
      { delay: 300, resetMapping: false },
    );
  };

  const handleModeChange = (nextMode: ImportMode) => {
    setMode(nextMode);
    setSubmitError(null);
    setExistingProjectId(null);
    if (
      nextMode !== 'create' &&
      targetProjectId === null &&
      defaultProjectId !== undefined &&
      projects.some((project) => project.id === defaultProjectId)
    ) {
      setTargetProjectId(defaultProjectId);
    }
  };

  const handleTargetProjectIdChange = (id: number | null) => {
    setTargetProjectId(id);
    setSubmitError(null);
    setExistingProjectId(null);
  };

  const handleProjectNameChange = (value: string) => {
    setProjectName(value);
    setSubmitError(null);
    setExistingProjectId(null);
  };

  const handleDescriptionChange = (value: string) => {
    setDescription(value);
  };

  /** 409 同名冲突后，一键切换到同一个已有工程的覆盖/合并模式。 */
  const handleUseExistingProject = (nextMode: 'replace' | 'merge') => {
    if (existingProjectId === null) return;
    setMode(nextMode);
    setTargetProjectId(existingProjectId);
    setSubmitError(null);
    setExistingProjectId(null);
    message.info(
      nextMode === 'replace'
        ? '已切换为“覆盖已有工程”，再次点击“开始导入”将清空目标工程现有 BOM 行。'
        : '已切换为“合并追加”，再次点击“开始导入”将按物料合并位号与数量。',
    );
  };

  const handleBackToUpload = () => {
    if (submitting) return;
    setSubmitError(null);
    setExistingProjectId(null);
    setStep('upload');
  };

  const handleContinueToPreview = () => {
    if (preview) setStep('preview');
  };

  const handleCancel = () => {
    if (submitting) return;
    onClose();
  };

  // 提交前置校验（同时展示在“开始导入”按钮旁）。
  let submitBlockedReason: string | null = null;
  if (!preview) {
    submitBlockedReason = '请先上传文件';
  } else if (refreshing || resetting) {
    submitBlockedReason = '正在刷新预览，请稍候…';
  } else if (isPreviewRowListEmpty(preview)) {
    submitBlockedReason = '没有可导入的数据行';
  } else if (mode === 'create') {
    if (!library && projectName.trim() === '') submitBlockedReason = '请填写工程名称';
  } else if (targetProjectId === null) {
    submitBlockedReason = projectsQuery.isLoading
      ? '正在加载工程列表…'
      : projects.length === 0
        ? '没有可选的已有工程，请改用“导入为新工程”'
        : '请选择目标工程';
  } else if (!projectsQuery.isLoading && projects.length === 0) {
    submitBlockedReason = '没有可选的已有工程，请改用“导入为新工程”';
  } else if (!projectsQuery.isLoading && !projects.some((project) => project.id === targetProjectId)) {
    submitBlockedReason = '目标工程已不存在，请重新选择';
  }

  const handleSubmit = async () => {
    if (!preview || submitting) return;
    if (submitBlockedReason !== null) {
      message.warning(submitBlockedReason);
      return;
    }
    const trimmedName = projectName.trim();
    if (!library && mode === 'create' && trimmedName === '') {
      message.error('请输入工程名称');
      return;
    }
    if (mode !== 'create' && targetProjectId === null) {
      message.error('请选择目标工程');
      return;
    }

    const body: ImportCommitRequest = {
      token: preview.token,
      project: {
        name: mode === 'create' ? trimmedName : '',
        description: description.trim(),
      },
      mode,
      target_project_id: mode === 'create' ? null : targetProjectId,
    };

    if (preview.kind === 'table') {
      body.sheet = sheet ?? preview.sheet ?? null;
      body.header_row = headerRow;
      body.mapping = mappingForCommit(mapping);
      body.attribute_columns = normalizeAttributeColumns(attributeColumns);
    }
    // 嘉立创工程类不发送 sheet/header_row/mapping/attribute_columns。

    setSubmitting(true);
    setSubmitError(null);
    setExistingProjectId(null);
    try {
      if (library) {
        setBatch({ body, rows: await apiPost<PreviewRow[]>('import/library/rows', body) });
        return;
      }
      const res = await apiPost<ImportCommitResponse>('import/commit', body);
      void queryClient.invalidateQueries({ queryKey: ['part'] });
      void queryClient.invalidateQueries({ queryKey: ['categories'] });
      setResult(res);
      setStep('done');
      void queryClient.invalidateQueries({ queryKey: ['projects'] });
      void queryClient.invalidateQueries({ queryKey: ['facets'] });
      void queryClient.invalidateQueries({ queryKey: ['parts'] });
      void queryClient.invalidateQueries({ queryKey: ['project'] });
    } catch (error: unknown) {
      const code = errorCode(error);
      const msg = errorMessage(error);
      setSubmitError(msg);
      if (code === 'PROJECT_NAME_EXISTS') {
        const existing =
          existingProjectIdFromError(error) ?? findProjectByName(projects, trimmedName)?.id ?? null;
        setExistingProjectId(existing);
        message.error({
          content: `${msg}。请修改工程名称，或改用“覆盖已有工程”/“合并追加”。`,
          duration: 5,
        });
      } else {
        message.error(msg);
      }
    } finally {
      setSubmitting(false);
    }
  };

  const previewForm: ImportPreviewFormProps = {
    sheet,
    headerRow,
    mapping,
    attributeColumns,
    refreshing,
    resetting,
    onSheetChange: handleSheetChange,
    onHeaderRowChange: handleHeaderRowChange,
    onMappingChange: handleMappingChange,
    onAttributeColumnsChange: handleAttributeColumnsChange,
  };

  const projectSettings = {
    mode,
    onModeChange: handleModeChange,
    projectName,
    onProjectNameChange: handleProjectNameChange,
    description,
    onDescriptionChange: handleDescriptionChange,
    projects,
    projectsLoading: projectsQuery.isLoading,
    projectsError: projectsQuery.isError ? errorMessage(projectsQuery.error) : null,
    onRetryProjects: () => {
      void projectsQuery.refetch();
    },
    targetProjectId,
    onTargetProjectIdChange: handleTargetProjectIdChange,
    existingProjectId,
    onUseExistingProject: handleUseExistingProject,
    submitError,
  };

  return (
    <Modal
      open={open}
      title={library ? '导入 BOM / 工程到物料库' : '导入工程'}
      width={1100}
      footer={null}
      onCancel={handleCancel}
      closable={!submitting}
      keyboard={!submitting}
      maskClosable={false}
      style={{ top: 32 }}
      styles={{ body: { maxHeight: 'calc(100vh - 180px)', overflowY: 'auto', paddingTop: 12 } }}
    >
      <Steps
        className="import-steps"
        current={STEP_INDEX[step]}
        size="small"
        items={[
          { title: '上传文件', description: library ? '选择清单或工程文件' : '选择工程或 BOM 文件' },
          { title: '预览与确认', description: library ? '核对实物数量' : '检查解析结果并设置工程' },
          { title: '完成', description: '查看导入结果' },
        ]}
      />

      {/* 上传步骤保持挂载，来回切换时保留已选文件列表；重置时通过 key 重建。 */}
      <div style={{ display: step === 'upload' ? undefined : 'none' }}>
        <ImportUploadStep
          library={library}
          uploadKey={uploadKey}
          uploading={uploading}
          error={uploadError}
          hasPreview={preview !== null}
          onFile={startUpload}
          onContinue={handleContinueToPreview}
        />
      </div>

      {step === 'preview' && preview && (
        <ImportPreviewStep
          preview={preview}
          form={previewForm}
          library={library}
          project={projectSettings}
          submitting={submitting}
          submitBlockedReason={submitBlockedReason}
          onBack={handleBackToUpload}
          onSubmit={() => {
            void handleSubmit();
          }}
        />
      )}

      {batch && <AddToLibraryModal open items={[]} fileRows={batch.rows}
        onClose={() => setBatch(undefined)}
        onImport={async quantities => {
          const res = await apiPost<LibraryResult>('import/library', { ...batch.body, quantities });
          setResult(res);
          return { ...res, parts: [] };
        }}
        onDone={() => { setBatch(undefined); setStep('done'); }} />}
      {step === 'done' && result && 'added' in result && (
        <>
          <Result status="success" title="入库完成"
            subTitle={`入库 ${result.added} 种，共 ${result.total_qty} 件`}
            extra={<Button type="primary" onClick={() => onDone()}>查看物料库</Button>} />
          <ImportWarnings warnings={result.warnings} />
        </>
      )}
      {step === 'done' && result && 'project_id' in result && (
        <ImportDoneStep
          result={result}
          onViewProject={() => onDone(result.project_id)}
          onContinue={resetAll}
          onClose={onClose}
        />
      )}
    </Modal>
  );
}
