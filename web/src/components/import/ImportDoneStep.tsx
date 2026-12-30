import { Button, Result } from 'antd';
import type { ImportCommitResponse, ImportMode } from '../../api/types';
import ImportWarnings from './ImportWarnings';
import { IMPORT_MODE_LABELS } from './importFormat';

const DONE_SUBTITLE: Record<ImportMode, string> = {
  create: '已新建工程并导入 BOM',
  replace: '已覆盖目标工程 BOM',
  merge: '已合并追加到目标工程',
};

export interface ImportDoneStepProps {
  result: ImportCommitResponse;
  onViewProject: () => void;
  onContinue: () => void;
  onClose: () => void;
}

/** 第三步：成功结果与后续操作。 */
export default function ImportDoneStep({
  result,
  onViewProject,
  onContinue,
  onClose,
}: ImportDoneStepProps) {
  return (
    <div className="import-done">
      <Result
        className="import-result"
        status="success"
        title="导入完成"
        subTitle={`${DONE_SUBTITLE[result.mode] ?? '导入完成'}：${result.project_name}`}
      />

      <div className="import-done-grid">
        <div className="import-done-item">
          <span className="import-done-label">工程名称</span>
          <span className="import-done-value">{result.project_name}</span>
        </div>
        <div className="import-done-item">
          <span className="import-done-label">导入模式</span>
          <span>{IMPORT_MODE_LABELS[result.mode] ?? result.mode}</span>
        </div>
        <div className="import-done-item">
          <span className="import-done-label">物料（新建 / 复用 / 补齐）</span>
          <span>
            {result.parts_created} / {result.parts_reused} / {result.parts_updated}
          </span>
        </div>
        <div className="import-done-item">
          <span className="import-done-label">BOM 行（新增 / 合并 / 移除）</span>
          <span>
            {result.lines_created} / {result.lines_merged} / {result.lines_removed}
          </span>
        </div>
        <div className="import-done-item">
          <span className="import-done-label">位号数</span>
          <span>{result.designator_count}</span>
        </div>
        <div className="import-done-item">
          <span className="import-done-label">总数量</span>
          <span>{result.total_qty}</span>
        </div>
        {result.assets_saved > 0 && (
          <div className="import-done-item">
            <span className="import-done-label">工程图片</span>
            <span>已保存 {result.assets_saved} 张原理图/PCB 预览图</span>
          </div>
        )}
      </div>

      <ImportWarnings warnings={result.warnings} />

      <div className="import-footer">
        <Button onClick={onClose}>关闭</Button>
        <div className="import-footer-right">
          <Button onClick={onContinue}>继续导入</Button>
          <Button type="primary" onClick={onViewProject}>
            查看工程 BOM
          </Button>
        </div>
      </div>
    </div>
  );
}
