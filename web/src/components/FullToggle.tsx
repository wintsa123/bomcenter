import { Button } from 'antd';
import { FullscreenOutlined, FullscreenExitOutlined } from '@ant-design/icons';

export default function FullToggle({ full, toggle }: { full:boolean; toggle:()=>void }) {
  return <Button size="small" icon={full ? <FullscreenExitOutlined/> : <FullscreenOutlined/>}
    onClick={toggle} aria-pressed={full}>{full ? '退出全屏' : '全屏'}</Button>;
}
