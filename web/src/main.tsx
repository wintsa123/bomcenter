import { LoginGate } from './components/Account';
import React from 'react';
import ReactDOM from 'react-dom/client';
import { HashRouter } from 'react-router-dom';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { App as AntApp, ConfigProvider } from 'antd';
import zhCN from 'antd/locale/zh_CN';
import { ModuleRegistry, AllCommunityModule } from 'ag-grid-community';
import 'ag-grid-community/styles/ag-grid.css';
import 'ag-grid-community/styles/ag-theme-quartz.css';
import App from './App';
import './theme.css';

// AG Grid 社区版全量模块（工程 BOM 明细表使用）
ModuleRegistry.registerModules([AllCommunityModule]);

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: 1,
      refetchOnWindowFocus: false,
      staleTime: 5_000,
    },
  },
});

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <ConfigProvider
      locale={zhCN}
      theme={{
        token: {
          colorPrimary: '#006e91',
          colorInfo: '#006e91',
          colorLink: '#006e91',
          colorText: '#112b40',
          colorTextSecondary: '#51697b',
          colorBorder: '#c6d6e1',
          colorBgLayout: 'transparent',
          fontFamily: 'inherit',
          borderRadius: 8,
          fontSize: 14,
        },
        components: {
          Table: { headerBg: '#edf5f9', rowHoverBg: '#effbff' },
          Button: { primaryShadow: '0 3px 8px #006e9126' },
          Menu: {
            itemColor: '#bdd1de', horizontalItemHoverColor: '#fff',
            horizontalItemSelectedColor: '#66efff', horizontalItemSelectedBg: '#31cde216',
            activeBarHeight: 3,
          },
        },
      }}
    >
      <AntApp>
        <QueryClientProvider client={queryClient}>
          <HashRouter>
            <LoginGate><App /></LoginGate>
          </HashRouter>
        </QueryClientProvider>
      </AntApp>
    </ConfigProvider>
  </React.StrictMode>,
);
