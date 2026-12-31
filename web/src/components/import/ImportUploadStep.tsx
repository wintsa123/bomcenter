import { Alert, Button, Upload } from 'antd';
import { CloudUploadOutlined } from '@ant-design/icons';
import type { UploadProps } from 'antd';
import { ACCEPT_IMPORT_FILES, formatBytes, MAX_IMPORT_BYTES } from './importFormat';

const { Dragger } = Upload;

export interface ImportUploadStepProps {
  /** 变化时重建 Dragger，清空其内部文件列表。 */
  library: boolean;
  uploadKey: number;
  uploading: boolean;
  error: string | null;
  hasPreview: boolean;
  onFile: (file: File) => void;
  onContinue: () => void;
}

export default function ImportUploadStep({
  library,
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
            <li>直接提取 BOM：嘉立创标准版（.json）、旧版 KiCad 或 gEDA（.sch）、LTspice（.asc）。</li>
            <li>Fritzing（.fz / .fzz）、IPC-2581（.xml / .ipc2581）、KiCad、PADS 与 Protel 网表（.net / .xml / .tel）可直接提取 BOM。</li>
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
          {library ? '支持 BOM 表格或 EDA 工程文件，仅登记实物，不创建工程。' : <>CSV / Excel 表头自动识别，可手动映射；<br />
          支持嘉立创工程包（.epro2 / .epro / .eprj3）、KiCad（.kicad_pcb / .kicad_sch /
          .zip）、Eagle（.sch / .brd / .zip）、Altium（.SchDoc / .PcbDoc / .zip）；<br />
          其余 EDA 格式（OrCAD / PADS / DipTrace / CADSTAR 等）在服务器配置
          kicad-cli 时可自动转换，否则请先导出 BOM（CSV/Excel）导入</> }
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
