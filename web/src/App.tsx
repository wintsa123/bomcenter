import { useEffect, useState } from 'react';
import { Button, Layout, Menu, Typography } from 'antd';
import { CloudUploadOutlined } from '@ant-design/icons';
import { Link, Navigate, Route, Routes, useLocation, useNavigate } from 'react-router-dom';
import { useQuery } from '@tanstack/react-query';
import PartsPage from './pages/parts/PartsPage';
import ProjectsPage from './pages/projects/ProjectsPage';
import ProjectDetailPage from './pages/projects/ProjectDetailPage';
import SettingsPage from './pages/settings/SettingsPage';
import { fetchSettings } from './pages/settings/settingsApi';
import ImportModal from './components/import/ImportModal';
import { ImportContext } from './importContext';

const { Header, Content } = Layout;

const navItems = [
  { key: '/parts', label: <Link to="/parts">物料库</Link> },
  { key: '/projects', label: <Link to="/projects">工程 BOM</Link> },
  { key: '/settings', label: <Link to="/settings">设置</Link> },
];

const DEFAULT_SITE_NAME = 'BOM 配件库';

function selectedNavKey(pathname: string): string {
  if (pathname.startsWith('/projects')) return '/projects';
  if (pathname.startsWith('/settings')) return '/settings';
  return '/parts';
}

export default function App() {
  const location = useLocation();
  const navigate = useNavigate();
  const [importOpen, setImportOpen] = useState(false);
  const [importProjectId, setImportProjectId] = useState<number | undefined>(undefined);

  // 站点名称保存在设置里（设置页修改后会 invalidate ['settings']，这里随之更新顶栏与标题）。
  const settingsQuery = useQuery({
    queryKey: ['settings'],
    queryFn: fetchSettings,
    staleTime: 30_000,
  });
  const siteName = (settingsQuery.data?.site_name ?? '').trim() || DEFAULT_SITE_NAME;

  useEffect(() => {
    document.title = siteName;
  }, [siteName]);

  const openImport = (defaultProjectId?: number) => {
    setImportProjectId(defaultProjectId);
    setImportOpen(true);
  };

  return (
    <ImportContext.Provider value={{ openImport }}>
      <Layout className="app-shell">
        <Header className="app-header">
          <Link to="/parts" className="app-brand">
            <span className="app-brand-mark">BOM</span>
            <span>{siteName}</span>
          </Link>
          <Menu
            mode="horizontal"
            className="app-nav"
            selectedKeys={[selectedNavKey(location.pathname)]}
            items={navItems}
          />
          <Button type="primary" icon={<CloudUploadOutlined />} onClick={() => openImport()}>
            导入 BOM / 嘉立创工程
          </Button>
        </Header>
        <Content className="app-content">
          <div className="page-wrap">
            <Routes>
              <Route path="/" element={<Navigate to="/parts" replace />} />
              <Route path="/parts" element={<PartsPage />} />
              <Route path="/projects" element={<ProjectsPage />} />
              <Route path="/projects/:id" element={<ProjectDetailPage />} />
              <Route path="/settings" element={<SettingsPage />} />
              <Route
                path="*"
                element={
                  <div className="panel">
                    <Typography.Title level={4}>页面不存在</Typography.Title>
                    <Typography.Text type="secondary">请从顶部导航进入。</Typography.Text>
                  </div>
                }
              />
            </Routes>
          </div>
        </Content>
      </Layout>
      <ImportModal
        open={importOpen}
        defaultProjectId={importProjectId}
        onClose={() => setImportOpen(false)}
        onDone={(projectId) => {
          setImportOpen(false);
          if (projectId) navigate(`/projects/${projectId}`);
        }}
      />
    </ImportContext.Provider>
  );
}
