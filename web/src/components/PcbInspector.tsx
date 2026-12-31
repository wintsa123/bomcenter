import FullToggle from './FullToggle';
import { useEffect, useRef, useState } from 'react';
import { Alert, Button, Checkbox, Image, Modal, Space, Spin } from 'antd';
import { useQuery } from '@tanstack/react-query';
import { apiGet, projectAssetUrl } from '../api/client';
import type { Board3dModel, ProjectAssetMeta } from '../api/types';
import './pcb-inspector.css';

type Props = { projectId: number; asset: ProjectAssetMeta; onClose: () => void };

export default function PcbInspector({projectId, asset, onClose}: Props) {
  const [full,setFull] = useState(false);
  const {data, isLoading} = useQuery({
    queryKey: ['pcb-inspect',projectId,asset.id],
    queryFn: () => apiGet<Board3dModel>(`projects/${projectId}/board3d`),
  });
  const boards = data ? [data,...(data.other_boards ?? [])] : [];
  const board = boards.find(b => b.doc_uuid && b.doc_uuid === asset.doc_uuid)
    ?? boards.find(b => !b.doc_uuid && b.name === asset.name);
  const src = projectAssetUrl(projectId,asset.id);
  return <Modal open width={full ? '100vw' : '96vw'} className={full ? 'pcb-full' : ''}
    style={{top:full ? 0 : 16}} footer={null} onCancel={onClose}
    title={<Space wrap>{asset.name}<FullToggle full={full} toggle={()=>setFull(!full)} /><a style={{fontSize:13}} href={src} target="_blank" rel="noreferrer">查看原图</a></Space>}>
    {isLoading ? <Spin/> : board?.pins ? <Layout model={board}/> : <>
      <Alert type="info" message="此图没有引脚数据。重新导入嘉立创专业版工程可更新布线。"/>
      <Image src={src} alt={asset.name} style={{maxHeight:'68vh',objectFit:'contain'}}/>
    </>}
  </Modal>;
}

type Hit = { label:string; net:string; unit:number };
const initial = {zoom:1,x:0,y:0};

function Layout({model:m}:{model:Board3dModel}) {
  const offsets = m.offsets ?? [[0,0]];
  const {width,height,outline} = m.board;
  const [dx,dy] = offsets[offsets.length-1];
  const w = width+dx, h = height+dy;
  const layers = {1:'顶层',2:'底层',3:'位号',...m.layers};
  const [hidden,setHidden] = useState<number[]>([]);
  const [hover,setHover] = useState<Hit>();
  const [locked,setLocked] = useState<Hit>();
  const active = locked ?? hover;
  const [view,setView] = useState(initial);
  const svg = useRef<SVGSVGElement>(null);
  const drag = useRef<{x:number;y:number;left:number;top:number}>();
  const visible = (id:number) => !hidden.includes(id);
  const zoom = (factor:number,x=0,y=0) => setView(v => {
    const next = Math.min(40,Math.max(1,v.zoom*factor));
    const ratio = next/v.zoom;
    return next===1 ? initial : {zoom:next,x:x-(x-v.x)*ratio,y:y-(y-v.y)*ratio};
  });
  useEffect(() => {
    const el = svg.current!;
    const wheel = (e:WheelEvent) => {
      e.preventDefault();
      const pt = new DOMPoint(e.clientX,e.clientY).matrixTransform(el.getScreenCTM()!.inverse());
      zoom(e.deltaY<0 ? 1.25 : .8,pt.x,pt.y);
    };
    el.addEventListener('wheel',wheel,{passive:false});
    return () => el.removeEventListener('wheel',wheel);
  },[]);
  const hit = (label:string,net:string,unit:number) => ({
    'data-net':net, 'data-pin':label,
    onPointerEnter:() => {if (!drag.current) setHover({label,net,unit});},
    onPointerLeave:() => setHover(undefined),
    onClick:() => setLocked(prev => prev?.net===net && prev.unit===unit ? undefined : {label,net,unit}),
  });
  return <div className="pcb-inspect">
    <div className="pcb-tools">
      <Space size={4}>
        <Button size="small" onClick={()=>zoom(.8)}>−</Button>
        <Button size="small" onClick={()=>setView(initial)}>复位</Button>
        <Button size="small" onClick={()=>zoom(1.25)}>＋</Button>
        <span>{Math.round(view.zoom*100)}%</span>
      </Space>
      {Object.entries(layers).map(([key,label]) => <Checkbox key={key} checked={visible(+key)}
        onChange={e=>setHidden(e.target.checked ? hidden.filter(i=>i!==+key) : [...hidden,+key])}>{label}</Checkbox>)}
      <Button size="small" type="link" onClick={()=>setHidden([])}>显示全部</Button>
    </div>
    <svg ref={svg} className="pcb-layout" viewBox={`${-w*.53} ${-h*.53} ${w*1.06} ${h*1.06}`}
      onPointerDown={e=>{drag.current={x:e.clientX,y:e.clientY,left:view.x,top:view.y};}}
      onPointerMove={e=>{
        const prev=drag.current;
        if (!prev || !e.buttons || Math.hypot(e.clientX-prev.x,e.clientY-prev.y)<3) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        const scale=e.currentTarget.getScreenCTM()!.a;
        setView({...view,x:prev.left+(e.clientX-prev.x)/scale,y:prev.top+(e.clientY-prev.y)/scale});
      }}
      onPointerUp={()=>{drag.current=undefined;}} onPointerCancel={()=>{drag.current=undefined;}}
      onClick={e=>{if (!(e.target as Element).closest('[data-net]')) setLocked(undefined);}}>
      <g transform={`translate(${view.x} ${view.y}) scale(${view.zoom} ${-view.zoom}) translate(${-w/2} ${-h/2})`}>
        {offsets.map(([x,y],unit)=>{
          const selected = (net:string) => active?.net && active.net===net && active.unit===unit;
          const tint = (net:string,color:string) => selected(net)?'#fff475':active?.net?'#516374':color;
          return <g key={unit} transform={`translate(${x} ${y})`}>
            <polygon points={outline.map(p=>p.join(',')).join(' ')} fill="#122e39" stroke="#9fc1c7" strokeWidth=".12"/>
            {m.zones?.map(([layer,net,path],i)=>visible(layer) && <path key={i} d={path} fillRule="evenodd"
              fill={tint(net,layer===1?'#e47556':layer===2?'#4a99fa':'#6ab395')}
              opacity={selected(net) ? .53 : .16} pointerEvents="none" />)}
            {m.traces?.map(([x1,y1,x2,y2,width,layer],i)=>{
              if (!visible(layer) || layer===11) return null;
              const net=m.trace_nets?.[i] ?? '';
              return <line key={i} {...hit('走线',net,unit)} x1={x1} x2={x2} y1={y1} y2={y2} strokeLinecap="round"
                stroke={tint(net,layer===1?'#ff806c':layer===2?'#66afff':'#94dbb1')} strokeWidth={Math.max(width,.09)}/>;
            })}
            {m.pads?.map(([cx,cy,a,b,angle,hole,layer],i)=>{
              if (!hole && layer!==12 && !visible(layer)) return null;
              const [ref,pin,net]=m.pins![i] ?? ['','',''];
              const label = [ref,pin].filter(Boolean).join(' · ') || (hole?'过孔':'焊盘');
              const fill=tint(net,hole?'#9cbfbd':'#efbd69');
              return <g key={i} transform={`translate(${cx} ${cy}) rotate(${angle})`} {...hit(label,net,unit)}>
                {hole ? <><circle r={Math.max(a,b,hole)/2} fill={fill}/><circle r={hole/2} fill="#07131d"/></>
                  : <rect x={-a/2} y={-b/2} width={a} height={b} rx=".06" fill={fill}/>}
                {pin && view.zoom>=1.8 && <text transform="scale(1 -1)" fontSize={Math.min(.48,b*.55,a/(pin.length*.7))} fill="#161b20">{pin}</text>}
              </g>;
            })}
            {visible(3) && m.components.map((p,i)=> <text key={i} fill="#f0f8ff" fontSize=".65"
              transform={`translate(${p.x} ${p.y}) scale(1 -1)`}>{p.designator}</text>)}
          </g>;
        })}
      </g>
    </svg>
    <div className="pcb-status" aria-live="polite">
      {active ? <><b>{active.label}</b>　{active.net || '无网络'} {offsets.length>1 && ` · 第 ${active.unit+1} 块`}</> : '悬停查看引脚与网络，点击锁定高亮 · 滚轮缩放，拖动平移'}
      {locked && <Button type="link" size="small" onClick={()=>setLocked(undefined)}>取消锁定</Button>}
    </div>
  </div>;
}
