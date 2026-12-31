import * as THREE from 'three';
import { apiUrl } from '../api/client';
import type { Board3dComponent } from '../api/types';

export type MeshData = {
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
  return p.model_id || p.code || p.package || '';
}

export async function downloadMeshes(project: number, components: Board3dComponent[], signal: AbortSignal) {
  const result: Record<string, MeshData> = Object.create(null);
  const jobs = new Map<string, Set<string>>();
  for (const p of components) {
    if (!p.code || !/^C\d{1,12}$/.test(p.code)) continue;
    const key = meshKey(p);
    if (!jobs.has(key)) jobs.set(key,new Set());
    jobs.get(key)!.add(p.code);
  }
  const queue = Array.from(jobs);
  await Promise.all(Array.from({length:4},async () => {
    while (!signal.aborted && queue.length) {
      const [key,codes] = queue.shift()!;
      for (const code of [...codes].slice(0,2)) {
        try {
          const r = await fetch(apiUrl(`projects/${project}/models/${code}`), {signal});
          if (r.status !== 200) continue;
          const mesh = parseMesh(await r.text());
          if (mesh) { result[key] = mesh; break; }
        } catch { if (signal.aborted) return; }
      }
    }
  }));
  return result;
}

// 工程中的偏移以 mil 为单位，参考点为封装原点和模型包围盒底面中心。
export function placeOnline(mesh: THREE.InstancedMesh, p: Board3dComponent, base: number, side: number) {
  const t = p.transform ?? Array(9).fill(0);
  const rad = THREE.MathUtils.degToRad;
  const g = mesh.geometry;
  if (!g.boundingBox) g.computeBoundingBox();
  const box = g.boundingBox!;
  const center = box.getCenter(new THREE.Vector3());
  const [x,y] = p.anchor ?? [p.x,p.y];
  const frame = new THREE.Matrix4().makeRotationFromEuler(new THREE.Euler(0,side < 0 ? Math.PI : 0,rad(p.rotation),'ZYX'));
  frame.setPosition(x,y,base);
  frame.multiply(new THREE.Matrix4().makeTranslation(t[6]*.0254,t[7]*.0254,t[8]*.0254));
  frame.multiply(new THREE.Matrix4().makeRotationFromEuler(new THREE.Euler(rad(t[5]),rad(t[4]),rad(t[3]),'ZYX')));
  frame.multiply(new THREE.Matrix4().makeTranslation(-center.x,-center.y,-box.min.z));
  mesh.setMatrixAt(mesh.count++,frame);
}
