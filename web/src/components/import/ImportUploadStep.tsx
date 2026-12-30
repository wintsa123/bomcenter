import { Alert, Button, Upload } from 'antd';
import { CloudUploadOutlined } from '@ant-design/icons';
import type { UploadProps } from 'antd';
import { ACCEPT_IMPORT_FILES, formatBytes, MAX_IMPORT_BYTES } from './importFormat';

const { Dragger } = Upload;

export interface ImportUploadStepProps {
  /** 变化时重建 Dragger，清空其内部文件列表。 */
  uploadKey: number;
  uploading: boolean;
  error: string | null;
  hasPreview: boolean;
  onFile: (file: File) => void;
  onContinue: () => void;
}

export default function ImportUploadStep({
  uploadKey,
  uploading,
  error,
  hasPreview,
  onFile,
  onContinue,
}: ImportUploadStepProps) {
  const handleBeforeUpload: UploadProps['beforeUpload'] = (file) => {
    // 返回 false：阻止 antd 自动上传，由向导自己调用 /api/import/preview（multipart）。
    onFile(file);
    return false;
  };

  return (
    <div className="import-upload-step">
      <Alert
        type="info"
        showIcon
        message="支持的格式"
        style={{ marginBottom: 16 }}
        description={
          <ul className="import-upload-hint-list">
            <li>
              CSV / Excel（.csv、.xlsx、.xls、.xlsb、.ods）：自动识别表头，下一步可手动调整字段映射。
            </li>
            <li>
              嘉立创专业版工程（.epro2、.epro、.eprj3 以及 .zip 压缩包）与 .esch、.esch2：直接解析为分组后的 BOM
              行；旧版 .eprj2 请先在嘉立创 EDA 中导出为 .epro2。
            </li>
            <li>单个文件不超过 {formatBytes(MAX_IMPORT_BYTES)}；表头行、工作表可在下一步切换。</li>
          </ul>
        }
      />
      <Dragger
        key={uploadKey}
        accept={ACCEPT_IMPORT_FILES}
        multiple={false}
        maxCount={1}
        disabled={uploading}
        beforeUpload={handleBeforeUpload}
        showUploadList={{ showPreviewIcon: false, showRemoveIcon: !uploading }}
        className="import-dragger"
      >
        <p className="ant-upload-drag-icon">
          <CloudUploadOutlined />
        </p>
        <p className="ant-upload-text">
          {uploading ? '正在解析文件，请稍候…' : '点击选择文件，或将文件拖拽到此处'}
        </p>
        <p className="ant-upload-hint">
          CSV / Excel 表头自动识别，可手动映射；嘉立创专业版导出的 .epro2 等直接解析；旧版 .eprj2
          请导出为 .epro2
        </p>
      </Dragger>
      {uploading && (
        <div className="import-uploading-hint">
          <span className="muted">正在上传并解析文件…</span>
        </div>
      )}
      {error && (
        <Alert
          style={{ marginTop: 16 }}
          type="error"
          showIcon
          message="文件解析失败"
          description={error}
        />
      )}
      {hasPreview && !uploading && (
        <div className="import-upload-continue">
          <Button onClick={onContinue}>返回上次解析结果（不重新上传）</Button>
        </div>
      )}
    </div>
  );
}
