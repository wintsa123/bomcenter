import { ZoomInOutlined, ZoomOutOutlined } from '@ant-design/icons';
import FullToggle from './FullToggle';
import { useEffect, useRef, useState } from 'react';
import { Alert, Button, Checkbox, Image, Modal, Space, Spin } from 'antd';
import { useQuery } from '@tanstack/react-query';
import { apiGet, projectAssetUrl } from '../api/client';
import type { BomItem, Board3dModel, ProjectAssetMeta } from '../api/types';
import './pcb-inspector.css';

type Props = { items:BomItem[]; projectId: number; asset: ProjectAssetMeta; onClose: () => void };

export default function PcbInspector({projectId, asset, onClose, items}: Props) {
  const [full,setFull] = useState(false);
  const {data, isLoading} = useQuery({
    queryKey: ['pcb-inspect',projectId,asset.id],
    queryFn: () => apiGet<Board3dModel>(`projects/${projectId}/board3d`),
  });
  const boards = data ? [data,...(data.other_boards ?? [])] : [];
  const board = boards.find(b => b.doc_uuid && b.doc_uuid === asset.doc_uuid)
    ?? boards.find(b => !b.doc_uuid && b.name === asset.name);
  const src = projectAssetUrl(projectId,asset.id);
  return <Modal open width={full ? '100vw' : '96vw'} className={full ? 'pcb-modal pcb-full' : 'pcb-modal'}
    style={{top:full ? 0 : 16}} footer={null} onCancel={onClose}
    title={<Space wrap>{asset.name}<span className="pcb-toggle"><FullToggle iconOnly full={full} toggle={()=>setFull(!full)} /></span><a style={{fontSize:13}} href={src} target="_blank" rel="noreferrer">查看原图</a></Space>}>
    {isLoading ? <Spin/> : board?.pins ? <Layout model={board} items={items}/> : <>
      <Alert type="info" message="此图没有引脚数据。重新导入嘉立创专业版工程可更新布线。"/>
      <Image src={src} alt={asset.name} style={{maxHeight:'68vh',objectFit:'contain'}}/>
    </>}
  </Modal>;
}

type Hit = { label:string; net:string; unit:number; ref?:string; index?:number };
const routeColor = (layer:number) => layer===1?'#fff475':layer===2?'#39f6ff':'#ff91ec';
const initial = {zoom:1,x:0,y:0};

function Layout({model:m,items}:{model:Board3dModel;items:BomItem[]}) {
  const offsets = m.offsets ?? [[0,0]];
  const {width,height,outline} = m.board;
  const [dx,dy] = offsets[offsets.length-1];
  const w = width+dx, h = height+dy;
  const layers = {1:'顶层',2:'底层',3:'位号',...m.layers};
  const [hidden,setHidden] = useState<number[]>([]);
  const [hover,setHover] = useState<Hit>();
  const [locked,setLocked] = useState<Hit>();
  const active = locked ?? hover;
  // 回流孔可带有电源或地网络，但没有走线接入。只高亮当前孔，不点亮整张网络。
  const pad = active?.index != null ? m.pads?.[active.index] : undefined;
  const isolated = !!(pad?.[5] && !active?.ref && !m.traces?.some(([x,y,u,v,width,layer],i) => {
    if (layer===11 || !active?.net || m.trace_nets?.[i]!==active.net) return false;
    const dx=u-x, dy=v-y;
    const t=Math.min(1,Math.max(0,((pad[0]-x)*dx+(pad[1]-y)*dy)/(dx*dx+dy*dy || 1)));
    return Math.hypot(pad[0]-x-t*dx,pad[1]-y-t*dy) <= (Math.max(pad[2],pad[3],pad[5])+width)/2+.001;
  }));
  const component = active?.ref ? m.components.find(c=>c.designator===active.ref) : undefined;
  const part = component && (items.find(item=>component.code && item.part.supplier_part===component.code)
    ?? items.find(item=>item.designators?.split(/[,，\s]+/).includes(component.designator)))?.part;
  const pins = component ? m.pins!.flatMap(([ref,num,net],i)=>ref===component.designator
    ? [{num,net,name:m.pin_names?.[i],i}] : []) : [];
  const pinName = active?.index != null && m.pin_names?.[active.index];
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
  const hit = (label:string,net:string,unit:number,ref?:string,index?:number) => {
    const target = {label,net,unit,ref,index};
    return {
      'data-net':net, 'data-pin':label,
      onPointerEnter:() => {if (!drag.current) setHover(target);},
      onPointerLeave:() => setHover(undefined),
      onClick:() => setLocked(prev => prev?.label===label && prev.net===net && prev.unit===unit && prev.index===index ? undefined : target),
    };
  };
  return <div className="pcb-inspect">
    <div className="pcb-tools">
      <Space size={4}>
        <Button size="small" title="缩小" aria-label="缩小" icon={<ZoomOutOutlined/>} onClick={()=>zoom(.8)} />
        <Button size="small" onClick={()=>setView(initial)}>复位</Button>
        <Button size="small" title="放大" aria-label="放大" icon={<ZoomInOutlined/>} onClick={()=>zoom(1.25)} />
        <span>{Math.round(view.zoom*100)}%</span>
      </Space>
      {Object.entries(layers).map(([key,label]) => <Checkbox key={key} checked={visible(+key)}
        onChange={e=>setHidden(e.target.checked ? hidden.filter(i=>i!==+key) : [...hidden,+key])}>{label}</Checkbox>)}
      <Button size="small" type="link" onClick={()=>setHidden([])}>显示全部</Button>
    </div>
    <div className="pcb-viewport">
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
          const selected = (net:string) => !isolated && active?.net && active.net===net && active.unit===unit;
          const tint = (net:string,color:string) => selected(net)?'#fff475':color;
          return <g key={unit} transform={`translate(${x} ${y})`}>
            <polygon points={outline.map(p=>p.join(',')).join(' ')} fill="#122e39" stroke="#9fc1c7" strokeWidth=".12"/>
            {m.zones?.map(([layer,net,path],i)=>visible(layer) && <path key={i} d={path} fillRule="evenodd"
              fill={layer===1?'#e47556':layer===2?'#4a99fa':'#6ab395'}
              opacity={.16} pointerEvents="none" />)}
            {m.components.map((c,i)=> visible(c.side==='bottom'?2:1) && <rect key={i}
              data-component={c.designator} {...hit(c.designator,'',unit,c.designator)}
              transform={`translate(${c.x} ${c.y}) rotate(${c.rotation})`}
              x={-c.width/2} y={-c.height/2} width={c.width} height={c.height}
              stroke={component===c && active?.unit===unit ? '#fff475':'none'} strokeWidth=".1" fill="transparent"/>)}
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
              const name = m.pin_names?.[i];
              const lines = view.zoom>=3 && ref ? [...new Set([pin,name,net].filter(Boolean))] : [pin];
              const sideways = Math.abs(Math.sin(angle*Math.PI/180))>.707;
              const font = Math.min(.46,(sideways?a:b)*.85/lines.length,(sideways?b:a)/(Math.max(...lines.map(v=>v?.length??0),1)*.64));
              const fill=active?.unit===unit && active.index===i ? '#fff475' : tint(net,hole?'#9cbfbd':'#efbd69');
              return <g key={i} transform={`translate(${cx} ${cy}) rotate(${angle})`} {...hit(label,net,unit,ref,i)}>
                {hole ? <><circle r={Math.max(a,b,hole)/2} fill={fill}/><circle r={hole/2} fill="#07131d"/></>
                  : <rect x={-a/2} y={-b/2} width={a} height={b} rx=".06" fill={fill}/>}
                {pin && view.zoom>=1.8 && <text transform={`rotate(${-angle}) scale(1 -1)`} fontSize={font}
                  stroke={hole?'#fff':'none'} strokeWidth={font*.22} paintOrder="stroke" fill="#161b20">
                  {lines.map((line,j)=><tspan key={j} x={0} y={(j-(lines.length-1)/2)*font} dominantBaseline="central">{line}</tspan>)}
                </text>}
              </g>;
            })}
            {visible(3) && m.components.map((p,i)=> visible(p.side==='bottom'?2:1) && <text key={i}
              {...hit(p.designator,'',unit,p.designator)} className="pcb-ref" fill="#f0f8ff" fontSize=".72"
              stroke="#132f3f" strokeWidth=".16" paintOrder="stroke"
              transform={`translate(${p.x} ${p.y}) scale(1 -1)`}>{p.designator}</text>)}
            {/* 部分电源网络完全由铺铜连接。按实际填充区高亮，避空区仍保持透明。 */}
            {active?.net && selected(active.net) && <g className="pcb-route" pointerEvents="none" strokeLinecap="round">
              <g opacity={.72} fillRule="evenodd" strokeLinejoin="round">
                {m.zones?.map(([layer,net,path],i) => net===active.net && (
                  <path key={i} d={path} data-layer={layer} fill={routeColor(layer)} fillOpacity={.26}
                    stroke={routeColor(layer)} strokeWidth={1.6} vectorEffect="non-scaling-stroke"/>
                ))}
              </g>
              {m.traces?.map(([x1,y1,x2,y2,,layer],i) => {
                if (m.trace_nets?.[i]!==active.net || !(layer===1 || layer===2 || layer>=15)) return null;
                return <line key={i} data-layer={layer} x1={x1} y1={y1} x2={x2} y2={y2}
                  vectorEffect="non-scaling-stroke" strokeWidth={3}
                  stroke={routeColor(layer)}/>;
              })}
            </g>}
          </g>;
        })}
      </g>
    </svg>
    {component && <aside className={locked ? 'pcb-info locked' : 'pcb-info'}>
      <strong>{component.designator}　{part?.mpn || part?.value || component.code}</strong>
      {part?.mpn && part.value && part.value!==part.mpn && <div>{part.value}</div>}
      <div>{[component.package, component.code].filter(Boolean).join(' · ')}</div>
      {active?.index!=null && <div className="pcb-pin-info">{active.label}　{pinName}　{active.net || '未连接'}</div>}
      {locked && pins.length>0 && <div className="pcb-pin-list">
        {pins.sort((a,b)=>a.num.localeCompare(b.num,'zh',{numeric:true})).map(({i,num,name,net})=>
          <button key={i} className={active?.index===i?'selected':''}
            onClick={()=>setLocked({...locked,index:i,label:`${component.designator} · ${num}`,net})}>
            <b>{num}</b><span>{name}</span><span>{net || '未连接'}</span>
          </button>)}
      </div>}
    </aside>}
    </div>
    <div className="pcb-status" aria-live="polite">
      {active ? <><b>{active.label}</b>　{pinName}　{active.net || (component && active.index==null ? '元件' : '无网络')} {offsets.length>1 && ` · 第 ${active.unit+1} 块`}</> : '悬停查看引脚与网络，点击锁定高亮 · 滚轮缩放，拖动平移'}
      {active?.net && !isolated && <span className="pcb-legend">走线与铺铜 · 黄 顶层 / 青 底层 / 粉 内层</span>}
      {locked && <Button type="link" size="small" onClick={()=>setLocked(undefined)}>取消锁定</Button>}
    </div>
  </div>;
}
