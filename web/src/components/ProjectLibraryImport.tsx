import { useState } from 'react';
import { Alert, Modal, Select, Spin } from 'antd';
import { useQuery } from '@tanstack/react-query';
import { apiGet, errorMessage } from '../api/client';
import type { ProjectDetail, ProjectSummary } from '../api/types';
import AddToLibraryModal from './AddToLibraryModal';

export default function ProjectLibraryImport({
  projectId, onClose,
}: { projectId?: number; onClose: () => void }) {
  const [id, setId] = useState(projectId);
  const projects = useQuery({
    queryKey: ['projects'],
    queryFn: () => apiGet<ProjectSummary[]>('projects'),
    enabled: id == null,
  });
  const detail = useQuery({
    queryKey: ['project', id],
    queryFn: () => apiGet<ProjectDetail>(`projects/${id}`),
    enabled: id != null,
  });

  if (detail.data && !detail.isError) {
    return <AddToLibraryModal open projectId={detail.data.project.id} items={detail.data.items}
      onClose={onClose} onDone={onClose} />;
  }
  const query = id == null ? projects : detail;
  return (
    <Modal open title="从已有工程导入物料库" footer={null} onCancel={onClose}>
      {query.isError ? (
        <Alert type="error" message={errorMessage(query.error)} />
      ) : query.isLoading ? <Spin /> : (
        <Select showSearch style={{ width: '100%' }} optionFilterProp="label"
          placeholder="选择工程" notFoundContent="没有可选工程" onChange={setId}
          options={projects.data?.map((p) => ({
            value: p.id,
            label: `${p.name}（${p.pending_part_count} 种待入库）`,
            disabled: !p.pending_part_count,
          }))} />
      )}
    </Modal>
  );
}
