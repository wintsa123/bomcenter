import { Alert, Button, Checkbox, Input, Radio, Select, Space } from 'antd';
import type { ImportMode, ProjectSummary } from '../../api/types';
import { findProjectByName } from './importFormat';

export interface ImportProjectSettingsProps {
  mode: ImportMode;
  onModeChange: (mode: ImportMode) => void;
  projectName: string;
  onProjectNameChange: (value: string) => void;
  description: string;
  onDescriptionChange: (value: string) => void;
  projects: ProjectSummary[];
  projectsLoading: boolean;
  projectsError: string | null;
  onRetryProjects: () => void;
  targetProjectId: number | null;
  onTargetProjectIdChange: (id: number | null) => void;
  /** 仅新建模式：是否以草稿工程导入（不占用库存，可稍后转为正式）。 */
  asDraft: boolean;
  onAsDraftChange: (value: boolean) => void;
  existingProjectId: number | null;
  onUseExistingProject: (mode: 'replace' | 'merge') => void;
  submitError: string | null;
  disabled: boolean;
}

function modeHint(mode: ImportMode): string {
  if (mode === 'replace') {
    return '覆盖：清空目标工程现有 BOM 行后导入本次数据，不删除物料库';
  }
  if (mode === 'merge') {
    return '合并：按物料合并位号与数量，相同物料累加数量并合并位号';
  }
  return '新建：创建一个新工程并导入 BOM';
}

/**
 * 工程设置区：导入模式（新建/覆盖/合并）与工程名/目标工程/描述。
 * 两类文件（表格 BOM 与嘉立创工程）通用。
 */
export default function ImportProjectSettings({
  mode,
  onModeChange,
  projectName,
  onProjectNameChange,
  description,
  onDescriptionChange,
  projects,
  projectsLoading,
  projectsError,
  onRetryProjects,
  targetProjectId,
  onTargetProjectIdChange,
  asDraft,
  onAsDraftChange,
  existingProjectId,
  onUseExistingProject,
  submitError,
  disabled,
}: ImportProjectSettingsProps) {
  const duplicate = mode === 'create' ? findProjectByName(projects, projectName) : undefined;
  const noProjects = !projectsLoading && !projectsError && projects.length === 0;
  const existingProject =
    existingProjectId !== null ? projects.find((project) => project.id === existingProjectId) : undefined;
  const canSwitchToExisting = existingProject !== undefined;

  return (
    <div className="import-project-settings">
      <div className="import-section-title">工程设置</div>
      <div className="import-mode-row">
        <Radio.Group
          value={mode}
          onChange={(event) => onModeChange(event.target.value as ImportMode)}
          optionType="button"
          buttonStyle="solid"
          disabled={disabled}
        >
          <Radio.Button value="create">新建工程</Radio.Button>
          <Radio.Button value="replace">覆盖已有工程</Radio.Button>
          <Radio.Button value="merge">合并追加</Radio.Button>
        </Radio.Group>
        <span className="import-mode-hint">{modeHint(mode)}</span>
      </div>

      {mode === 'create' ? (
        <>
          <div className="import-form-grid">
            <div className="import-form-item">
              <label htmlFor="import-project-name">
                工程名称 <span className="import-required">*</span>
              </label>
              <Input
                id="import-project-name"
                value={projectName}
                onChange={(event) => onProjectNameChange(event.target.value)}
                maxLength={100}
                showCount
                placeholder="请输入工程名称（不超过 100 个字符）"
                disabled={disabled}
                allowClear
              />
            </div>
            <div className="import-form-item">
              <label htmlFor="import-project-desc">描述（可选）</label>
              <Input.TextArea
                id="import-project-desc"
                value={description}
                onChange={(event) => onDescriptionChange(event.target.value)}
                autoSize={{ minRows: 1, maxRows: 3 }}
                placeholder="可选：填写工程描述"
                disabled={disabled}
              />
            </div>
          </div>
          <div className="import-draft-option">
            <Checkbox
              checked={asDraft}
              onChange={(event) => onAsDraftChange(event.target.checked)}
              disabled={disabled}
            >
              导入为草稿（不占用库存，可稍后转为正式）
            </Checkbox>
            <div className="import-hint">
              草稿工程不计入库存占用，也不能装配扣减；在工程页可随时「转为正式」。
            </div>
          </div>
        </>
      ) : (
        <div className="import-form-grid">
          <div className="import-form-item">
            <label htmlFor="import-target-project">
              目标工程 <span className="import-required">*</span>
            </label>
            <Select<number>
              id="import-target-project"
              value={targetProjectId ?? undefined}
              onChange={(value) => onTargetProjectIdChange(typeof value === 'number' ? value : null)}
              options={projects.map((project) => ({ value: project.id, label: project.name }))}
              loading={projectsLoading}
              placeholder={projectsLoading ? '正在加载工程列表…' : '请选择目标工程'}
              showSearch
              optionFilterProp="label"
              notFoundContent={projectsLoading ? '加载中…' : '暂无工程'}
              disabled={disabled}
            />
          </div>
          <div className="import-form-item">
            <label htmlFor="import-project-desc">描述（可选）</label>
            <Input.TextArea
              id="import-project-desc"
              value={description}
              onChange={(event) => onDescriptionChange(event.target.value)}
              autoSize={{ minRows: 1, maxRows: 3 }}
              placeholder="留空则保留目标工程原描述；填写后更新目标工程描述"
              disabled={disabled}
            />
          </div>
        </div>
      )}

      {mode === 'create' && duplicate && (
        <Alert
          style={{ marginTop: 12 }}
          type="warning"
          showIcon
          message={`已存在同名工程「${duplicate.name}」`}
          description="请修改工程名称，或改用“覆盖已有工程”/“合并追加”。（不修改也可以提交，后端会返回同名冲突）"
        />
      )}

      {mode !== 'create' && noProjects && (
        <Alert
          style={{ marginTop: 12 }}
          type="warning"
          showIcon
          message="目前没有可选的已有工程"
          description="请改用“新建工程”，或先创建一个工程后再使用覆盖/合并。"
        />
      )}

      {mode !== 'create' && projectsError && (
        <Alert
          style={{ marginTop: 12 }}
          type="error"
          showIcon
          message="工程列表加载失败"
          description={projectsError}
          action={
            <Button size="small" onClick={onRetryProjects}>
              重试
            </Button>
          }
        />
      )}

      {submitError && (
        <Alert
          style={{ marginTop: 12 }}
          type="error"
          showIcon
          message="导入失败"
          description={submitError}
          action={
            canSwitchToExisting ? (
              <Space direction="vertical" size={4}>
                <Button size="small" onClick={() => onUseExistingProject('replace')}>
                  改为覆盖已有工程
                </Button>
                <Button size="small" onClick={() => onUseExistingProject('merge')}>
                  改为合并追加
                </Button>
              </Space>
            ) : undefined
          }
        />
      )}
    </div>
  );
}
