import { Button } from 'antd';
import { ExpandOutlined, CompressOutlined } from '@ant-design/icons';

export default function FullToggle({ full, toggle, iconOnly }: { iconOnly?:boolean; full:boolean; toggle:()=>void }) {
  const label = full ? '退出全屏' : '全屏';
  return <Button size="small" aria-label={label} title={label} type={iconOnly?'text':'default'} icon={full ? <CompressOutlined/> : <ExpandOutlined/>}
    onClick={toggle} aria-pressed={full}>{!iconOnly && label}</Button>;
}
