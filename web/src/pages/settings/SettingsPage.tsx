import { Tabs, Typography } from 'antd';
import { FolderOutlined, TagOutlined } from '@ant-design/icons';
import AttributesPanel from './AttributesPanel';
import CategoriesPanel from './CategoriesPanel';
import './settings.css';

const { Title } = Typography;

export default function SettingsPage() {
  return (
    <>
      <div className="page-head">
        <div>
          <Title level={2} className="page-title">
            分类与属性
          </Title>
          <div className="page-subtitle">
            管理物料分类与自定义属性定义。分类用于物料库侧栏筛选与 BOM 分组，属性用于记录耐压、容差等参数。
          </div>
        </div>
      </div>

      <div className="panel settings-panel">
        <Tabs
          className="settings-tabs"
          defaultActiveKey="categories"
          items={[
            {
              key: 'categories',
              label: (
                <span>
                  <FolderOutlined /> 分类管理
                </span>
              ),
              children: <CategoriesPanel />,
            },
            {
              key: 'attributes',
              label: (
                <span>
                  <TagOutlined /> 属性管理
                </span>
              ),
              children: <AttributesPanel />,
            },
          ]}
        />
      </div>
    </>
  );
}
