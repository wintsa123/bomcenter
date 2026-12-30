import { Alert, Tag } from 'antd';
import type { ImportWarning } from '../../api/types';

export interface ImportWarningsProps {
  warnings: ImportWarning[] | null | undefined;
}

/** 导入解析/提交提示列表：显示行号 + 消息，超过高度可滚动。 */
export default function ImportWarnings({ warnings }: ImportWarningsProps) {
  const list = warnings ?? [];
  if (list.length === 0) return null;
  const hasError = list.some((warning) => warning.level === 'error');
  return (
    <Alert
      className="import-warnings"
      type={hasError ? 'error' : 'warning'}
      showIcon
      message={`解析提示（${list.length} 条）`}
      description={
        <ul className="import-warning-list">
          {list.map((warning, index) => (
            <li key={`${warning.code}-${warning.row ?? 'na'}-${index}`}>
              {warning.row !== null && warning.row !== undefined && (
                <Tag className="import-warning-row-tag">第 {warning.row} 行</Tag>
              )}
              <span>{warning.message}</span>
            </li>
          ))}
        </ul>
      }
    />
  );
}
