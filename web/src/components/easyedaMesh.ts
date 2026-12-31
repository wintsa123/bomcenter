import * as THREE from 'three';
import { apiUrl } from '../api/client';
import occtJs from 'occt-import-js/dist/occt-import-js.js?url';
import occtWasm from 'occt-import-js/dist/occt-import-js.wasm?url';
import type { Board3dComponent,BomItem,Matching } from '../api/types';

export type MeshData = {
  source?: string;
  positions: number[];
  indices: number[];
  colors: [number, number, number, number][];
};

// EasyEDA 的 OBJ 内嵌材质，忽略外部库和纹理引用。
function parseMesh(text: string): MeshData | undefined {
  const vertices: number[] = [], positions: number[] = [], indices: number[] = [];
  const colors: MeshData['colors'] = [];
  const materials = new Map<string, number[]>();
  const lookup = new Map<number, number>();
  let material = '';
  for (const line of text.split('\n')) {
    const [key, ...args] = line.trim().split(/\s+/);
    if (key === 'newmtl') material = args[0];
    if (key === 'Kd') materials.set(material, args.map(Number));
    if (key === 'v') {
      const point = args.slice(0,3).map(Number);
      if (point.length !== 3 || !point.every(n => Math.abs(n) < 1000)) return;
      vertices.push(...point);
    }
    if (key === 'usemtl') {
      const [r,g,b] = materials.get(args[0]) ?? [.55,.56,.57];
      if (![r,g,b].every(n => n >= 0 && n <= 1)) return;
      colors.push([positions.length / 3,r*r,g*g,b*b]);
      lookup.clear();
    }
    if (key === 'f') {
      if (args.length !== 3 || indices.length >= 600000) return;
      for (const token of args) {
        const i = (Number(token.split('/')[0])-1)*3;
        if (!Number.isInteger(i) || i < 0 || i+2 >= vertices.length) return;
        if (!lookup.has(i)) {
          lookup.set(i,positions.length/3);
          positions.push(vertices[i],vertices[i+1],vertices[i+2]);
        }
        indices.push(lookup.get(i)!);
      }
    }
  }
  if (!indices.length) return;
  return {positions,indices,colors};
}

export function meshKey(p: Board3dComponent) {
  return p.resourceKey || p.model_id || p.code || p.package || '';
}

function standardShape(p:Board3dComponent) {
  const explicit=p.cad?.path.replace(/\.(wrl|stp)$/i,'.step');
  if(explicit && /^[\w+.-]+\.3dshapes\/[\w+.-]+\.step$/.test(explicit))return explicit;
  const pkg=p.package?.split(':').pop() ?? '';
  const size=/^(?:[RCL]_?)?(0201|0402|0603|0805|1206|1210|2010|2512)(?:_\d{4}Metric)?$/i.exec(pkg)?.[1];
  const kind=p.designator[0]?.toUpperCase();
  const family:Record<string,string>={R:'Resistor',C:'Capacitor',L:'Inductor'};
  const metric:Record<string,string>={'0201':'0603','0402':'1005','0603':'1608','0805':'2012','1206':'3216','1210':'3225','2010':'5025','2512':'6332'};
  if(size && family[kind])return `${family[kind]}_SMD.3dshapes/${kind}_${size}_${metric[size]}Metric.step`;
  if(/^SOT-23(?:-[56])?$/.test(pkg))return `Package_TO_SOT_SMD.3dshapes/${pkg}.step`;
  if(/^(?:LQFP|TQFP|QFP)-\d+_\d+x\d+mm_P[\d.]+mm$/.test(pkg))return `Package_QFP.3dshapes/${pkg}.step`;
  if(/^(?:SOIC|TSSOP|SSOP)-\d+_[\w.]+$/.test(pkg))return `Package_SO.3dshapes/${pkg}.step`;
}

export async function downloadMeshes(project:number, components:Board3dComponent[], signal:AbortSignal, items:BomItem[], embedded:Record<string,string>) {
  const result: Record<string, MeshData> = Object.create(null);
  const jobs=new Map<string,Promise<MeshData|undefined>>();
  const matches=new Map<number,Promise<Matching|undefined>>();
  const refs=new Map<string,number>(),codes=new Map<string,number>();
  for(const row of items){
    if(row.part.supplier_part)codes.set(row.part.supplier_part.toUpperCase(),row.part_id);
    for(const ref of row.designators.split(/[,，\s]+/))if(ref)refs.set(ref,row.part_id);
  }
  let worker:Worker|undefined;
  const pending=new Map<number,(m?:MeshData)=>void>();
  let sequence=0;
  const stop=()=>{worker?.terminate();worker=undefined;for(const done of pending.values())done();pending.clear()};
  signal.addEventListener('abort',stop);
  const step=(bytes:Uint8Array)=>new Promise<MeshData|undefined>(resolve=>{
    if(signal.aborted)return resolve(undefined);
    if(!worker){
      worker=new Worker(new URL('./step.worker.js',import.meta.url));
      worker.onmessage=({data})=>pending.get(data.id)?.(data.mesh);
      worker.onerror=stop;
    }
    const id=++sequence;
    const timer=setTimeout(stop,20000);
    pending.set(id,m=>{pending.delete(id);clearTimeout(timer);resolve(m)});
    worker.postMessage({bytes,id,js:new URL(occtJs,document.baseURI).href,wasm:new URL(occtWasm,document.baseURI).href},[bytes.buffer]);
  });
  const get=async (path:string,source:string,local?:string)=>{
    let mesh;
    if(local)mesh=await step(Uint8Array.from(atob(local),c=>c.charCodeAt(0)));
    else {
      const r=await fetch(apiUrl(path),{signal});
      if(r.status!==200)return;
      mesh=source==='嘉立创'?parseMesh(await r.text()):await step(new Uint8Array(await r.arrayBuffer()));
    }
    if(mesh)mesh.source=source;
    return mesh;
  };
  const queue=[...components];
  try {
    await Promise.all(Array.from({length:4},async()=>{
      while(queue.length && !signal.aborted){
        const p=queue.shift()!;
        const id=(p.code && codes.get(p.code)) || refs.get(p.designator);
        let m:Matching|undefined;
        if(id){
          if(!matches.has(id)) matches.set(id,fetch(apiUrl(`parts/${id}/match?preview=true`),{signal}).then(r=>r.ok?r.json():undefined).catch(()=>undefined));
          m=await matches.get(id);
        }
        const code=m ? m.code : p.code;
        const file=p.cad?.path.split('/').pop()?.toLowerCase();
        const shape=standardShape(p);
        const choices:[string,string,string?,string?][]=[];
        if(m?.uploaded)choices.push([`parts/${id}/step`,'上传 STEP']);
        if(file && Object.prototype.hasOwnProperty.call(embedded,file))choices.push(['embedded/'+file,'工程 STEP',embedded[file]]);
        if(shape && p.cad && m?.source!=='手动指定')choices.push(['models/kicad?path='+encodeURIComponent(shape),'KiCad']);
        if(code && /^C\d{1,12}$/.test(code))choices.push([`projects/${project}/models/${code}`,'嘉立创',undefined,code===p.code?p.model_id:undefined]);
        if(shape && (!p.cad || m?.source==='手动指定'))choices.push(['models/kicad?path='+encodeURIComponent(shape),'KiCad']);
        for(const [path,source,local,group] of choices){
          if(signal.aborted)return;
          const key='resource:'+(group||path);
          if(!jobs.has(key))jobs.set(key,get(path,source,local).catch(()=>undefined));
          const mesh=await jobs.get(key);
          if(mesh){p.resourceKey=key;result[key]=mesh;break;}
        }
      }
    }));
  } finally {signal.removeEventListener('abort',stop);stop()}
  return result;
}

// 工程中的偏移以 mil 为单位，参考点为封装原点和模型包围盒底面中心。
export function placeOnline(mesh: THREE.InstancedMesh, p: Board3dComponent, base: number, side: number, source?:string) {
  const cad=source==='KiCad'||source==='工程 STEP' ? p.cad : undefined;
  if(cad){
    const [x,y]=cad.origin;
    const [u,v,w]=cad.offset;
    const [a,b,c]=cad.rotate.map(THREE.MathUtils.degToRad);
    const frame=new THREE.Matrix4().makeRotationFromEuler(new THREE.Euler(side<0?Math.PI:0,0,THREE.MathUtils.degToRad(p.rotation),'ZYX'));
    frame.setPosition(x,y,base);
    frame.multiply(new THREE.Matrix4().makeTranslation(u,v,w));
    frame.multiply(new THREE.Matrix4().makeRotationFromEuler(new THREE.Euler(-a,-b,-c,'ZYX')));
    frame.scale(new THREE.Vector3().fromArray(cad.scale));
    mesh.setMatrixAt(mesh.count++,frame);
    return;
  }
  const t = source==='嘉立创' && p.transform || Array(9).fill(0);
  const rad = THREE.MathUtils.degToRad;
  const g = mesh.geometry;
  if (!g.boundingBox) g.computeBoundingBox();
  const box = g.boundingBox!;
  const center = box.getCenter(new THREE.Vector3());
  const [x,y] = source==='嘉立创' && p.anchor || [p.x,p.y];
  const frame = new THREE.Matrix4().makeRotationFromEuler(new THREE.Euler(0,side < 0 ? Math.PI : 0,rad(p.rotation),'ZYX'));
  frame.setPosition(x,y,base);
  frame.multiply(new THREE.Matrix4().makeTranslation(t[6]*.0254,t[7]*.0254,t[8]*.0254));
  frame.multiply(new THREE.Matrix4().makeRotationFromEuler(new THREE.Euler(rad(t[5]),rad(t[4]),rad(t[3]),'ZYX')));
  frame.multiply(new THREE.Matrix4().makeTranslation(-center.x,-center.y,-box.min.z));
  mesh.setMatrixAt(mesh.count++,frame);
}
