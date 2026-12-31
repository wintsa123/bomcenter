import { useEffect, useRef, useState } from 'react';
import { Alert, Button, Empty, Select, Spin } from 'antd';
import { ReloadOutlined } from '@ant-design/icons';
import * as THREE from 'three';
import { RoundedBoxGeometry } from 'three/addons/geometries/RoundedBoxGeometry.js';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { apiGet, errorMessage } from '../api/client';
import { downloadMeshes, meshKey, placeOnline, type MeshData } from './easyedaMesh';
import type { Board3dModel,BomItem } from '../api/types';

type PackageMeshes = Record<string, MeshData>;

export interface Board3DViewerProps {
  projectId: number;
  items: BomItem[];
  /** 视图高度（CSS 值，默认 56vh）。 */
  height?: string;
}

type View = 'angled' | 'front' | 'back';

/**
 * PCB 3D 预览：根据后端从 PCB 文件计算出的板框与元件位置（`GET /api/projects/{id}/board3d`）
 * 用 Three.js 渲染，可拖动旋转 / 滚轮缩放 / 右键平移。
 */
export default function Board3DViewer({ projectId, items, height = '56vh' }: Board3DViewerProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [packages, setPackages] = useState<PackageMeshes>({});
  const [online, setOnline] = useState<PackageMeshes>({});
  const [models, setModels] = useState<Board3dModel[]>([]);
  const [selected, setSelected] = useState(0);
  const model = models[selected];
  const copies = model?.offsets?.length ?? 1;
  const [dx,dy] = model?.offsets?.[copies-1] ?? [0,0];
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const viewRef = useRef<((view: View) => void) | null>(null);

  // 1) 拉取模型
  useEffect(() => {
    let cancelled = false;
    const controller = new AbortController();
    setOnline({});
    setModels([]);
    setLoading(true);
    setError(null);
    setPackages({});
    apiGet<Board3dModel>(`projects/${projectId}/board3d`)
      .then(async data => {
        if (cancelled) return;
        setSelected(0);
        const boards = [data, ...(data.other_boards ?? [])];
        const components = boards.flatMap(b => b.components);
        const result = await downloadMeshes(projectId, components, controller.signal,items,data.embedded_steps ?? {});
        if (cancelled) return;
        if (components.some(p => p.package && !/^PRESS-/i.test(p.package) && !result[meshKey(p)])) {
          const meshes = await apiGet<PackageMeshes>(`projects/${projectId}/models`).catch(() => ({}));
          if (cancelled) return;
          setPackages(meshes);
        }
        setOnline(result);
        setModels(boards);
        setLoading(false);
      })
      .catch((err) => {
        if (!cancelled) {
          setError(errorMessage(err));
          setModels([]);
          setLoading(false);
        }
      });
    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [projectId, reloadKey]);

  // 2) 渲染
  useEffect(() => {
    const container = containerRef.current;
    if (!container || !model) return;
    let renderer: THREE.WebGLRenderer;
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true });
    } catch {
      setError('无法启动 WebGL 2，请开启浏览器硬件加速或更换支持 WebGL 2 的浏览器。');
      return;
    }
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    renderer.shadowMap.enabled = true;
    renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    renderer.domElement.style.display = 'block';
    container.appendChild(renderer.domElement);

    const scene = new THREE.Scene();
    scene.background = new THREE.Color('#e3e9f0');
    scene.add(new THREE.HemisphereLight(0xffffff, 0xdbeafe, 1.25));
    const { outline, width, height, thickness } = model.board;
    const radius = Math.hypot(width+dx, height+dy);
    for (const side of [1, -1]) {
      const light = new THREE.DirectionalLight(0xfff8ed, 1.8);
      light.target.position.set((width+dx)/2,(height+dy)/2,0);
      light.position.set((width+dx)/2 - radius*.45, (height+dy)/2 + radius*.55, side*radius);
      light.castShadow = true;
      light.shadow.mapSize.set(1536,1536);
      light.shadow.normalBias = .045;
      light.shadow.bias = -.00015;
      const extent = radius*.7;
      Object.assign(light.shadow.camera, {left:-extent, right:extent, top:extent, bottom:-extent, far:radius*3});
      light.shadow.camera.updateProjectionMatrix();
      scene.add(light,light.target);
    }

    const pcb = new THREE.Group();
    scene.add(pcb);
    const contour = outline?.length >= 3 ? outline : [[0, 0], [width, 0], [width, height], [0, height]];
    const shape = new THREE.Shape(contour.map(([x, y]) => new THREE.Vector2(x, y)));
    const holes = new Set<string>();
    for (const [x,y,,, ,hole] of model.pads ?? []) {
      if (hole < 0.75 || holes.size >= 256 || x <= hole/2 || y <= hole/2 ||
          x >= width-hole/2 || y >= height-hole/2 || holes.has(`${x},${y}`)) continue;
      holes.add(`${x},${y}`);
      const path = new THREE.Path();
      path.absarc(x, y, hole/2, 0, Math.PI*2, true);
      shape.holes.push(path);
    }
    const board = new THREE.ExtrudeGeometry(shape, { depth: thickness, bevelEnabled: false });
    // 挤出几何体的默认 UV 为板面毫米坐标，两面使用独立阻焊、铜箔和丝印纹理。
    const uv = board.getAttribute('uv');
    const normal = board.getAttribute('normal');
    const index = board.index;
    for (let i=0; i<uv.count; i++) uv.setXY(i, uv.getX(i)/width, uv.getY(i)/height);
    const faces = board.groups[0];
    const material = (side: number) => {
      const canvas = document.createElement('canvas');
      const scale = Math.min(35, 3072 / Math.max(width, height));
      canvas.width = Math.max(1, Math.ceil(width * scale));
      canvas.height = Math.max(1, Math.ceil(height * scale));
      const ctx = canvas.getContext('2d')!;
      ctx.setTransform(canvas.width/width, 0, 0, -canvas.height/height, 0, canvas.height);
      ctx.fillStyle = '#086346';
      ctx.fillRect(0,0,width,height);
      ctx.lineCap = 'round';
      for (const [x,y,u,v,w,layer] of model.traces ?? []) {
        if (layer !== side && layer !== side+2) continue;
        ctx.strokeStyle = layer === side ? '#127658' : '#f6f7dc';
        ctx.lineWidth = Math.max(.05,w);
        ctx.beginPath();ctx.moveTo(x,y);ctx.lineTo(u,v);ctx.stroke();
      }
      for (const [x,y,w,d,a,hole,layer] of model.pads ?? []) {
        if (layer && layer !== side && !hole && layer !== 12) continue;
        ctx.save();ctx.translate(x,y);ctx.rotate(a*Math.PI/180);
        ctx.fillStyle = layer ? '#edc17d' : '#699c81';
        if (hole > 0) {
          ctx.beginPath();ctx.arc(0,0,Math.max(w,d,hole)/2,0,2*Math.PI);ctx.fill();
          if (hole < .75) {
            ctx.fillStyle = '#112f2d';
            ctx.beginPath();ctx.arc(0,0,hole/2,0,2*Math.PI);ctx.fill();
          }
        } else ctx.fillRect(-w/2,-d/2,w,d);
        ctx.restore();
      }
      ctx.fillStyle = '#f2f3db';
      ctx.textAlign = 'center';
      ctx.font = 'bold 1px sans-serif';
      for (const p of model.components) {
        if ((p.side === 'bottom') !== (side === 2)) continue;
        ctx.save();ctx.translate(p.x,p.y);ctx.rotate(p.rotation*Math.PI/180);
        ctx.scale(side === 2 ? -1 : 1,-1);
        ctx.fillText(p.designator,0,-p.height/2-.18,Math.max(2,p.width));
        ctx.restore();
      }
      const map = new THREE.CanvasTexture(canvas);
      map.colorSpace = THREE.SRGBColorSpace;
      map.anisotropy = Math.min(8,renderer.capabilities.getMaxAnisotropy());
      return new THREE.MeshStandardMaterial({ map, roughness: .48 });
    };
    const caps = [material(1),material(2)];
    // Three.js 按底面、顶面顺序生成相同数量的三角形。
    const half = faces.count / 2;
    faces.count = half;
    faces.materialIndex = normal.getZ(index?.getX(0) ?? 0) < 0 ? 1 : 0;
    board.groups[1].materialIndex = 2;
    board.addGroup(half,half,1-faces.materialIndex);
    pcb.add(new THREE.Mesh(board,[...caps,new THREE.MeshStandardMaterial({color:'#bc9d62'})]));

    // 每种在线或 STEP 封装只上传一份几何，拼板和重复料号共享实例。
    const detailed = new Map<string, THREE.InstancedMesh>();
    const counts = new Map<string, number>();
    for (const p of model.components) {
      const key = online[meshKey(p)] ? meshKey(p) : p.package;
      if (key && (online[key] || packages[key]?.positions)) counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    for (const [name, count] of counts) {
      const { positions, indices, colors } = online[name] ?? packages[name];
      const geometry = new THREE.BufferGeometry();
      geometry.setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
      geometry.setIndex(indices);
      geometry.computeVertexNormals();
      const rgb = new Float32Array(positions.length);
      for (const [i, [start, r, g, b]] of colors.entries()) {
        const end = colors[i + 1]?.[0] ?? positions.length / 3;
        for (let j = start; j < end; j++) {
          rgb[j*3] = r;
          rgb[j*3+1] = g;
          rgb[j*3+2] = b;
        }
      }
      geometry.setAttribute('color', new THREE.BufferAttribute(rgb, 3));
      const mesh = new THREE.InstancedMesh(geometry,
        new THREE.MeshStandardMaterial({vertexColors:true, roughness:.47, metalness:.12}), count);
      mesh.count = 0;
      detailed.set(name, mesh);
      pcb.add(mesh);
    }
    const parts = new THREE.InstancedMesh(new RoundedBoxGeometry(1,1,1,1,.07),
      new THREE.MeshStandardMaterial({ roughness:.55 }), model.components.length*3);
    const metal = new THREE.InstancedMesh(new THREE.BoxGeometry(),
      new THREE.MeshStandardMaterial({color:'#c5cbd0',roughness:.28,metalness:.38}),
      (model.pads?.length ?? 0) + model.components.length*2);
    const barrels = new THREE.InstancedMesh(new THREE.CylinderGeometry(.5,.5,32).rotateX(Math.PI/2),
      new THREE.MeshStandardMaterial({roughness:.42}),model.components.length*2);
    const pose = new THREE.Object3D();
    const color = new THREE.Color();
    for (const mesh of [parts,metal,barrels]) mesh.count=0;
    const place = (mesh: THREE.InstancedMesh,x:number,y:number,z:number,a:number,w:number,d:number,h:number,tint?:string) => {
      pose.position.set(x,y,z);pose.rotation.z=a;pose.scale.set(w,d,h);pose.updateMatrix();
      mesh.setMatrixAt(mesh.count,pose.matrix);
      if (tint) mesh.setColorAt(mesh.count,color.set(tint));
      mesh.count++;
    };
    for (const [x,y,w,d,a,hole,layer] of model.pads ?? []) {
      if (!hole && w>0 && d>0 && (layer===1 || layer===2))
        place(metal,x,y,layer===1 ? thickness+.043 : -.043,a*Math.PI/180,w*.93,d*.93,.086);
    }
    for (const p of model.components) {
      const { width:w,height:d,height_mm:h,designator:ref }=p;
      const a=THREE.MathUtils.degToRad(p.rotation);
      const side=p.side==='bottom' ? -1 : 1;
      const base=side===1 ? thickness : 0;
      const remote = online[meshKey(p)] && detailed.get(meshKey(p));
      if (remote) {
        placeOnline(remote,p,base,side,online[meshKey(p)].source);
        continue;
      }
      const step = detailed.get(p.package ?? '');
      if (step) {
        pose.position.set(p.x,p.y,base);
        pose.rotation.set(0,side < 0 ? Math.PI : 0,a,'ZYX');
        pose.scale.setScalar(1);
        pose.updateMatrix();
        step.setMatrixAt(step.count++,pose.matrix);
        pose.rotation.set(0,0,0);
        continue;
      }
      const z=base+side*(h/2+.065);
      const diameter = Number(/(?:^|_)BD([0-9.]+)/i.exec(p.package ?? '')?.[1]);
      if (/^PRESS-/i.test(p.package ?? '')) continue;
      if (diameter > 0 && diameter <= 100 && /^(C|BZ)/i.test(ref)) {
        const height = Math.max(h,diameter*(ref.startsWith('BZ') ? .8 : 1));
        place(barrels,p.x,p.y,base+side*height/2,a,diameter,diameter,height,'#242933');
        const cap = ref.startsWith('BZ') ? .22 : .92;
        place(barrels,p.x,p.y,base+side*height,a,diameter*cap,diameter*cap,.08,cap < .5 ? '#0c1217' : '#c3ced4');
      } else if (/^C/i.test(ref) && /electrolytic|cap-smd|cap-th|radial/i.test(p.package ?? '')) {
        place(barrels,p.x,p.y,z,a,w,d,h,'#243038');
        place(barrels,p.x,p.y,z+side*h/2,a,w*.94,d*.94,.08,'#c3ced4');
      } else if (/^[RC]\d/i.test(ref) && w>d*1.2) {
        place(parts,p.x,p.y,z,a,w*.5,d*.76,h,/^C/i.test(ref)?'#bb8957':'#252933');
        for (const offset of [-w*.32,w*.32])
          place(metal,p.x+offset*Math.cos(a),p.y+offset*Math.sin(a),z,a,w*.15,d*.78,h);
      } else if (/^(J|CN|P)\d/i.test(ref)) {
        place(parts,p.x,p.y,z,a,w*.92,d*.92,h,/USB/i.test(p.package ?? '')?'#b8bec0':'#dfdac7');
        place(parts,p.x,p.y,z+side*h*.5,a,w*.72,d*.63,.05,'#393d41');
      } else if (!/^(MH|TP)\d/i.test(ref)) {
        place(parts,p.x,p.y,z,a,w*.75,d*.75,h,'#252932');
        if (/^U/i.test(ref)) place(parts,p.x,p.y,z+side*h/2,a,w*.44,.16,.03,'#818389');
      }
    }
    pcb.add(parts,metal,barrels);
    pcb.traverse(obj => {
      if (obj instanceof THREE.Mesh) {
        obj.castShadow = obj.geometry !== board;
        obj.receiveShadow = true;
      }
    });
    // 旋转相机时装配本身不变。
    renderer.shadowMap.autoUpdate = false;
    renderer.shadowMap.needsUpdate = true;
    for (const [x,y] of model.offsets?.slice(1) ?? []) {
      const copy = pcb.clone();
      copy.position.set(x,y,0);
      scene.add(copy);
    }
    const bounds = new THREE.Box3().setFromObject(scene);
    const center = bounds.getCenter(new THREE.Vector3());
    const span = bounds.getSize(new THREE.Vector3()).length();
    const camera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0.01, span * 8);
    const controls = new OrbitControls(camera, renderer.domElement);
    controls.minZoom = 0.2;
    controls.maxZoom = 30;
    const render = () => renderer.render(scene, camera);
    const fit = (view: View) => {
      const w = container.clientWidth;
      const h = container.clientHeight;
      if (!w || !h) return;
      renderer.setSize(w, h);
      camera.zoom = 1;
      camera.position.set(0, view === 'angled' ? -0.65 : 0, view === 'back' ? -1 : 1)
        .normalize().multiplyScalar(span * 2).add(center);
      controls.target.copy(center);
      controls.update();
      camera.updateMatrixWorld();
      const size = bounds.clone().applyMatrix4(camera.matrixWorldInverse).getSize(new THREE.Vector3());
      const half = Math.max(size.y, size.x * h / w) * 0.56;
      camera.top = half;
      camera.bottom = -half;
      camera.right = half * w / h;
      camera.left = -camera.right;
      camera.updateProjectionMatrix();
      render();
    };
    let current: View = 'angled';
    viewRef.current = (view) => {
      current = view;
      fit(view);
    };
    fit(current);
    controls.addEventListener('change', render);
    const observer = new ResizeObserver(() => fit(current));
    observer.observe(container);

    return () => {
      viewRef.current = null;
      observer.disconnect();
      controls.removeEventListener('change', render);
      controls.dispose();
      for (const cap of caps) cap.map?.dispose();
      scene.traverse(obj => { if (obj instanceof THREE.InstancedMesh) obj.dispose(); });
      pcb.traverse((obj) => {
        if (obj instanceof THREE.Mesh) {
          obj.geometry.dispose();
          for (const mat of [obj.material].flat()) mat.dispose();
        }
      });
      scene.traverse(obj => { if (obj instanceof THREE.DirectionalLight) obj.shadow.dispose(); });
      renderer.dispose();
      renderer.domElement.remove();
    };
  }, [model, packages, online, dx, dy]);


  return (
    <div className="board3d-viewer">
      {loading && (
        <div className="board3d-status" style={{ height }}>
          <Spin />
          <span className="muted">正在加载 3D 模型…</span>
        </div>
      )}
      {!loading && error && (
        <div style={{ padding: 16 }}>
          <Alert
            type="error"
            showIcon
            message="3D 预览加载失败"
            description={error}
            action={
              <Button size="small" onClick={() => setReloadKey((k) => k + 1)}>
                重试
              </Button>
            }
          />
        </div>
      )}
      {!loading && !error && model && (
        <>
          {models.length > 1 && <Select aria-label="选择 PCB" value={selected} onChange={setSelected}
            style={{ width: 'min(420px, 100%)', marginBottom: 8 }}
            options={models.map((m, value) => ({ value, label: m.name || `PCB ${value + 1}` }))} />}
          <div ref={containerRef} className="board3d-canvas" style={{ height }} />
          <div className="board3d-hint">
            <div>
              <Button size="small" type="text" onClick={() => viewRef.current?.('front')}>正面</Button>
              <Button size="small" type="text" onClick={() => viewRef.current?.('back')}>背面</Button>
              <Button size="small" type="text" onClick={() => viewRef.current?.('angled')}>复位</Button>
            </div>
            <span>拖动旋转 · 滚轮缩放 · 右键平移</span>
            <span className="muted">
              板 {(model.board.width+dx).toFixed(1)} × {(model.board.height+dy).toFixed(1)} mm · 元件{' '}
              {model.components.length*copies} 个
              {['嘉立创','KiCad','上传 STEP','工程 STEP','装配 STEP','近似封装'].map(label=>{
                const n=model.components.filter(p=>(online[meshKey(p)]?.source ||
                  (p.package && packages[p.package]?.positions ? '装配 STEP' : /^PRESS-/.test(p.package??'')?'焊盘':'近似封装'))===label).length;
                return n ? ` · ${label} ${n*copies} 个` : '';
              })}
            </span>
            <Button
              size="small"
              type="text"
              icon={<ReloadOutlined />}
              onClick={() => setReloadKey((k) => k + 1)}
            >
              重新加载
            </Button>
          </div>
        </>
      )}
      {!loading && !error && !model && <Empty description="没有可显示的 3D 模型" />}
    </div>
  );
}
