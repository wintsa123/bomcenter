import { useState } from 'react';
import { Alert, App, Button, Empty, Popconfirm, Space, Spin, Tag, Tooltip, Typography } from 'antd';
import {
  CloudUploadOutlined,
  DeleteOutlined,
  EditOutlined,
  PlusOutlined,
  RightOutlined,
} from '@ant-design/icons';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link, useNavigate } from 'react-router-dom';
import { apiDelete, apiGet, errorMessage } from '../../api/client';
import type { ProjectSummary } from '../../api/types';
import { useImportOpener } from '../../importContext';
import ProjectFormModal from '../../components/ProjectFormModal';
import {
  formatCount,
  formatDateTime,
  sourceTypeColor,
  sourceTypeLabel,
} from '../../components/partUtils';
import './projects.css';

export default function ProjectsPage() {
  const { message } = App.useApp();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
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

  const openCreate = () => setFormState({ open: true, project: null });
  const openEdit = (project: ProjectSummary) => setFormState({ open: true, project });
  const closeForm = () => setFormState((prev) => ({ ...prev, open: false }));

  const handleSaved = (saved: ProjectSummary) => {
    const wasEdit = formState.project != null;
    setFormState((prev) => ({ ...prev, open: false }));
    if (wasEdit) {
      message.success('工程信息已更新');
      return;
    }
    message.success('工程已创建');
    if (saved?.id != null) navigate(`/projects/${saved.id}`);
  };

  return (
    <div>
      <div className="page-head">
        <div>
          <Typography.Title level={3} className="page-title">
            工程 BOM
          </Typography.Title>
          <div className="page-subtitle">
            按工程管理 BOM 明细；可从 CSV / Excel / 嘉立创工程文件导入，也可新建空工程后手动维护。
            {projects.length > 0 && ` 当前共 ${formatCount(projects.length)} 个工程。`}
          </div>
        </div>
        <Space wrap>
          <Button icon={<CloudUploadOutlined />} onClick={() => openImport()}>
            导入 BOM / 嘉立创工程
          </Button>
          <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
            新建工程
          </Button>
        </Space>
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
          <Empty
            description={
              <div>
                <div className="projects-empty-title">还没有工程</div>
                <div className="muted">
                  导入 BOM / 嘉立创工程文件，或新建一个空工程后手动维护 BOM 行。
                </div>
              </div>
            }
          >
            <Space wrap>
              <Button icon={<CloudUploadOutlined />} onClick={() => openImport()}>
                导入 BOM / 嘉立创工程
              </Button>
              <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
                新建工程
              </Button>
            </Space>
          </Empty>
        </div>
      ) : (
        <div className="project-grid">
          {projects.map((project) => (
            <div className="project-card" key={project.id}>
              <div className="project-card-head">
                <Link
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

              <div
                className="project-card-desc"
                title={project.description || undefined}
              >
                {project.description || '暂无描述'}
              </div>

              <div className="project-card-stats">
                <div className="project-card-stat">
                  <span className="k">行数</span>
                  <span className="v">{formatCount(project.line_count)}</span>
                </div>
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
                <span className="project-card-updated">
                  更新于 {formatDateTime(project.updated_at)}
                </span>
                <div className="project-card-actions">
                  <Button
                    type="link"
                    size="small"
                    icon={<RightOutlined />}
                    onClick={() => navigate(`/projects/${project.id}`)}
                  >
                    进入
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
                  <Popconfirm
                    title="删除工程？"
                    description="删除后将移除该工程的 BOM 行；物料库中的物料会保留。"
                    okText="删除"
                    cancelText="取消"
                    okButtonProps={{ danger: true }}
                    onConfirm={async () => {
                      try {
                        await deleteMutation.mutateAsync(project);
                      } catch {
                        // 错误已在 onError 中提示
                      }
                    }}
                  >
                    <Button
                      type="text"
                      size="small"
                      danger
                      icon={<DeleteOutlined />}
                      aria-label="删除工程"
                    />
                  </Popconfirm>
                </div>
              </div>
            </div>
          ))}
        </div>
      )}

      <ProjectFormModal
        open={formState.open}
        project={formState.project}
        onCancel={closeForm}
        onSaved={handleSaved}
      />
    </div>
  );
}
