import { DndContext, MouseSensor, TouchSensor, KeyboardSensor, closestCenter, useSensor, useSensors, type DragEndEvent } from '@dnd-kit/core';
import { SortableContext, useSortable, rectSortingStrategy, arrayMove, sortableKeyboardCoordinates } from '@dnd-kit/sortable';
import { CSS } from '@dnd-kit/utilities';
import { useState } from 'react';
import { Alert, App, Button, Empty, Spin, Tag, Tooltip, Typography } from 'antd';
import {
  InboxOutlined,
  CloudUploadOutlined,
  DeleteOutlined,
  EditOutlined,
} from '@ant-design/icons';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link, useNavigate } from 'react-router-dom';
import { apiDelete, apiGet, apiPost, errorMessage } from '../../api/client';
import type { ProjectSummary } from '../../api/types';
import { useImportOpener } from '../../importContext';
import ProjectLibraryImport from '../../components/ProjectLibraryImport';
import ProjectFormModal from '../../components/ProjectFormModal';
import {
  formatCount,
  formatDateTime,
  sourceTypeColor,
  sourceTypeLabel,
} from '../../components/partUtils';
import './projects.css';

interface ProjectStatusBadge {
  label: string;
  color: string;
}

function projectStatusBadge(
  project: Pick<ProjectSummary, 'stock_consumed'>,
): ProjectStatusBadge {
  if (project.stock_consumed) return { label: '已扣减', color: 'green' };
  return { label: '待装配', color: 'blue' };
}

function SortableCard({ id, children }: { id: number; children: React.ReactNode }) {
  const navigate = useNavigate();
  const {setNodeRef, listeners, attributes, transform, transition, isDragging} = useSortable({
    id, transition: {duration: 230, easing: 'cubic-bezier(.2,.8,.2,1)'},
  });
  return <div ref={setNodeRef} {...attributes} {...listeners}
    className={isDragging ? 'project-card dragging' : 'project-card'}
    style={{ transform: CSS.Translate.toString(transform), transition }}
    onClick={e => {
      if (!(e.target as Element).closest('a, .project-card-actions')) navigate(`/projects/${id}`);
    }}>{children}</div>;
}

export default function ProjectsPage() {
  const { message, modal } = App.useApp();
  const queryClient = useQueryClient();

  const { openImport } = useImportOpener();

  const [formState, setFormState] = useState<{ open: boolean; project: ProjectSummary | null }>({
    open: false,
    project: null,
  });

  const projectsQuery = useQuery<ProjectSummary[]>({
    queryKey: ['projects'],
    queryFn: () => apiGet<ProjectSummary[]>('projects'),
  });

  const projects = projectsQuery.data ?? [];
  const sensors = useSensors(
    useSensor(MouseSensor, {activationConstraint:{delay:300,tolerance:6}}),
    useSensor(TouchSensor, {activationConstraint:{delay:350,tolerance:8}}),
    useSensor(KeyboardSensor, {coordinateGetter:sortableKeyboardCoordinates}),
  );
  const order = useMutation({
    mutationFn: (ids:number[]) => apiPost('projects/order', ids),
    onError: error => message.error(errorMessage(error)),
    onSettled: () => queryClient.invalidateQueries({queryKey:['projects']}),
  });
  const reorder = ({active,over}:DragEndEvent) => {
    if (!over || active.id === over.id || order.isPending) return;
    const from = projects.findIndex(p => p.id === active.id);
    const to = projects.findIndex(p => p.id === over.id);
    if (from < 0 || to < 0) return;
    const next = arrayMove(projects, from, to);
    queryClient.setQueryData(['projects'], next);
    order.mutate(next.map(p => p.id));
  };

  const deleteMutation = useMutation<void, unknown, ProjectSummary>({
    mutationFn: (project) => apiDelete(`projects/${project.id}`),
    onSuccess: (_data, project) => {
      message.success(`已删除工程「${project.name}」`);
      queryClient.invalidateQueries({ queryKey: ['projects'] });
      queryClient.invalidateQueries({ queryKey: ['facets'] });
      queryClient.invalidateQueries({ queryKey: ['parts'] });
      queryClient.invalidateQueries({ queryKey: ['part'] });
      queryClient.removeQueries({ queryKey: ['project', project.id] });
    },
    onError: (error) => {
      message.error(errorMessage(error));
    },
  });

  const [libraryId, setLibraryId] = useState<number>();
  const openEdit = (project: ProjectSummary) => setFormState({ open: true, project });
  const closeForm = () => setFormState((prev) => ({ ...prev, open: false }));

  const handleSaved = () => {
    closeForm();
    message.success('工程信息已更新');
  };

  return (
    <div>
      <div className="page-head">
        <div>
          <Typography.Title level={3} className="page-title">
            工程
          </Typography.Title>
          <div className="page-subtitle">
            点击卡片进入工程，长按拖动排序。
            {projects.length > 0 && ` 当前共 ${formatCount(projects.length)} 个工程。`}
          </div>
        </div>
        <Button type="primary" icon={<CloudUploadOutlined />} onClick={() => openImport()}>
          导入工程
        </Button>
        {libraryId != null && (
          <ProjectLibraryImport projectId={libraryId} onClose={() => setLibraryId(undefined)} />
        )}
      </div>

      {projectsQuery.isLoading ? (
        <div className="panel projects-empty" style={{ textAlign: 'center' }}>
          <Spin />
        </div>
      ) : projectsQuery.isError ? (
        <Alert
          type="error"
          showIcon
          message="工程列表加载失败"
          description={errorMessage(projectsQuery.error)}
          action={
            <Button size="small" onClick={() => projectsQuery.refetch()}>
              重试
            </Button>
          }
        />
      ) : projects.length === 0 ? (
        <div className="panel projects-empty">
          <Empty description="还没有工程" />
        </div>
      ) : (
        <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={reorder}>
        <SortableContext items={projects} strategy={rectSortingStrategy}>
        <div className="project-grid">
          {projects.map((project) => {
            const status = projectStatusBadge(project);
            const deleteDescription = project.stock_consumed
              ? '该工程已扣减库存，删除不会自动返还库存，请先撤销扣减。删除后将移除该工程的 BOM 行；物料库中的物料会保留。'
              : '删除后将移除该工程的 BOM 行；物料库中的物料会保留。';
            return (
              <SortableCard key={project.id} id={project.id}>
                <div className="project-card-head">
                  <Link
                    draggable={false}
                    to={`/projects/${project.id}`}
                    className="project-card-name"
                    title={project.name}
                  >
                    {project.name}
                  </Link>
                  <Tag
                    color={sourceTypeColor(project.source_type)}
                    className="project-source-tag"
                  >
                    {sourceTypeLabel(project.source_type)}
                  </Tag>
                </div>

                <div className="project-card-tags">
                  <Tag color={status.color} className="project-status-tag">
                    {status.label}
                  </Tag>
                  {project.shortage_count > 0 && (
                    <Tag color="red">缺料 {formatCount(project.shortage_count)}</Tag>
                  )}
                  {project.asset_count > 0 && (
                    <Tag color="cyan">原理图/PCB {formatCount(project.asset_count)}</Tag>
                  )}
                </div>

                <div
                  className="project-card-desc"
                  title={project.description || undefined}
                >
                  {project.description || '暂无描述'}
                </div>

                <div className="project-card-stats">
                  <div className="project-card-stat">
                    <span className="k">物料数</span>
                    <span className="v">{formatCount(project.part_count)}</span>
                  </div>
                  <div className="project-card-stat">
                    <span className="k">总数量</span>
                    <span className="v">{formatCount(project.total_qty)}</span>
                  </div>
                  <div className="project-card-stat">
                    <span className="k">分类数</span>
                    <span className="v">{formatCount(project.category_count)}</span>
                  </div>
                </div>

                {project.source_file && (
                  <div className="project-card-file" title={project.source_file}>
                    来源文件：{project.source_file}
                  </div>
                )}

                <div className="project-card-foot">
                  <div className="project-card-times">
                    <span className="project-card-updated">
                      更新于 {formatDateTime(project.updated_at)}
                    </span>
                    {project.stock_consumed && project.consumed_at && (
                      <Tooltip
                        title={`装配扣减时间：${formatDateTime(project.consumed_at)}`}
                      >
                        <span className="project-card-consumed">
                          扣减于 {formatDateTime(project.consumed_at)}
                        </span>
                      </Tooltip>
                    )}
                  </div>
                  <div className="project-card-actions" onMouseDown={e => e.stopPropagation()}
                    onTouchStart={e => e.stopPropagation()} onKeyDown={e => e.stopPropagation()}>
                    <Button type="primary" ghost size="small" icon={<InboxOutlined />}
                      disabled={!project.line_count}
                      onClick={() => setLibraryId(project.id)}>
                      BOM 入库
                    </Button>
                    <Tooltip title="编辑名称与描述">
                      <Button
                        type="text"
                        size="small"
                        icon={<EditOutlined />}
                        onClick={() => openEdit(project)}
                        aria-label="编辑工程"
                      />
                    </Tooltip>
                    <Button type="text" size="small" danger icon={<DeleteOutlined />} aria-label="删除工程"
                      onClick={() => modal.confirm({
                        title: `删除工程「${project.name}」？`, content: deleteDescription,
                        centered:true, okText:'删除', cancelText:'取消', okButtonProps:{ danger:true },
                        onOk: () => deleteMutation.mutateAsync(project),
                      })} />
                  </div>
                </div>
              </SortableCard>
            );
          })}
        </div>
        </SortableContext>
        </DndContext>
      )}

      {formState.project && <ProjectFormModal
        open={formState.open}
        project={formState.project}
        onCancel={closeForm}
        onSaved={handleSaved}
      />}
    </div>
  );
}
