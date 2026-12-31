import { useEffect, useRef, useState } from 'react';
import { Alert, Button, Empty, Spin } from 'antd';
import { ReloadOutlined } from '@ant-design/icons';
import * as THREE from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { apiGet, errorMessage } from '../api/client';
import type { Board3dModel } from '../api/types';

export interface Board3DViewerProps {
  projectId: number;
  /** 视图高度（CSS 值，默认 56vh）。 */
  height?: string;
}

type View = 'angled' | 'front' | 'back';

/**
 * PCB 3D 预览：根据后端从 PCB 文件计算出的板框与元件位置（`GET /api/projects/{id}/board3d`）
 * 用 Three.js 渲染，可拖动旋转 / 滚轮缩放 / 右键平移。
 */
export default function Board3DViewer({ projectId, height = '56vh' }: Board3DViewerProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [model, setModel] = useState<Board3dModel | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const viewRef = useRef<((view: View) => void) | null>(null);

  // 1) 拉取模型
  useEffect(() => {
    let cancelled = false;
    setModel(null);
    setLoading(true);
    setError(null);
    apiGet<Board3dModel>(`projects/${projectId}/board3d`)
      .then((data) => {
        if (!cancelled) {
          setModel(data);
          setLoading(false);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(errorMessage(err));
          setModel(null);
          setLoading(false);
        }
      });
    return () => {
      cancelled = true;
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
    renderer.domElement.style.display = 'block';
    container.appendChild(renderer.domElement);

    const scene = new THREE.Scene();
    scene.background = new THREE.Color('#eef2f6');
    scene.add(new THREE.HemisphereLight(0xffffff, 0xdbeafe, 1.65));
    for (const side of [1, -1]) {
      const light = new THREE.DirectionalLight(0xfff8ed, 2.1);
      light.position.set(-0.5, 0.8, side);
      scene.add(light);
    }

    const { outline, width, height, thickness } = model.board;
    const pcb = new THREE.Group();
    scene.add(pcb);
    const contour = outline?.length >= 3 ? outline : [[0, 0], [width, 0], [width, height], [0, height]];
    const shape = new THREE.Shape(contour.map(([x, y]) => new THREE.Vector2(x, y)));
    const board = new THREE.ExtrudeGeometry(shape, { depth: thickness, bevelEnabled: false });
    pcb.add(new THREE.Mesh(board, [
      new THREE.MeshStandardMaterial({ color: '#147854', roughness: 0.68 }),
      new THREE.MeshStandardMaterial({ color: '#beaa76', roughness: 0.95 }),
    ]));

    // 共用几何体与材质，大板只需一次绘制全部元件。
    const parts = new THREE.InstancedMesh(
      new THREE.BoxGeometry(),
      new THREE.MeshStandardMaterial({ roughness: 0.6, metalness: 0.12 }),
      model.components.length * 3,
    );
    const pose = new THREE.Object3D();
    const color = new THREE.Color();
    let count = 0;
    for (const part of model.components) {
      const { width: w, height: d, height_mm: h } = part;
      const angle = THREE.MathUtils.degToRad(part.rotation);
      const z = part.side === 'bottom' ? -h / 2 : thickness + h / 2;
      const box = (offset: number, length: number, tint: string) => {
        pose.position.set(part.x + offset * Math.cos(angle), part.y + offset * Math.sin(angle), z);
        pose.scale.set(length, d, h);
        pose.rotation.z = angle;
        pose.updateMatrix();
        parts.setMatrixAt(count, pose.matrix);
        parts.setColorAt(count++, color.set(tint));
      };
      if (/^[RC]\d/i.test(part.designator) && w > d * 1.3) {
        box(0, w * 0.64, /^C/i.test(part.designator) ? '#ce9c65' : '#283142');
        box(-w * 0.41, w * 0.18, '#c3cbd1');
        box(w * 0.41, w * 0.18, '#c3cbd1');
      } else {
        box(0, w, /^(J|CN|P)\d/i.test(part.designator) ? '#dbd9ce' : '#283142');
      }
    }
    parts.count = count;
    pcb.add(parts);

    const bounds = new THREE.Box3().setFromObject(pcb);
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
      parts.dispose();
      pcb.traverse((obj) => {
        if (obj instanceof THREE.Mesh) {
          obj.geometry.dispose();
          for (const mat of [obj.material].flat()) mat.dispose();
        }
      });
      renderer.dispose();
      renderer.domElement.remove();
    };
  }, [model]);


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
          <div ref={containerRef} className="board3d-canvas" style={{ height }} />
          <div className="board3d-hint">
            <div>
              <Button size="small" type="text" onClick={() => viewRef.current?.('front')}>正面</Button>
              <Button size="small" type="text" onClick={() => viewRef.current?.('back')}>背面</Button>
              <Button size="small" type="text" onClick={() => viewRef.current?.('angled')}>复位</Button>
            </div>
            <span>拖动旋转 · 滚轮缩放 · 右键平移</span>
            <span className="muted">
              板 {model.board.width.toFixed(1)} × {model.board.height.toFixed(1)} mm · 元件{' '}
              {(model.components ?? []).length} 个（封装示意）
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
