// 将嘉立创装配 STEP 中的封装移回局部坐标，按封装复用。仅处理本机可信的 CAD 导出。
const fs = require('node:fs');
const assert = require('node:assert/strict');
const [step, boardJson, output] = process.argv.slice(2);
assert(output, '用法: node scripts/step-models.cjs assembly.step board.json models.json');
const board = JSON.parse(fs.readFileSync(boardJson));
const round = n => Math.round(n * 1000) / 1000;
function bounds(mesh) {
  const min = [Infinity,Infinity,Infinity], max = min.map(n => -n);
  mesh.attributes.position.array.forEach((n,i) => {
    const k=i%3;
    min[k]=Math.min(min[k],n);
    max[k]=Math.max(max[k],n);
  });
  return {min,max};
}
require('occt-import-js')().then(occt => {
  const data = occt.ReadStepFile(fs.readFileSync(step), {
    linearUnit:'millimeter', linearDeflectionType:'absolute_value', linearDeflection:0.035, angularDeflection:0.35,
  });
  assert(data.success, '无法解析装配 STEP');
  const nodes = data.root.children[0].children;
  const pcb = nodes.find(n => n.name.startsWith('Board~'));
  assert(pcb?.meshes.length, '找不到嘉立创板体');
  const {min,max} = bounds(data.meshes[pcb.meshes[0]]);
  assert(Math.abs(max[0]-min[0]-board.board.width)<0.1 && Math.abs(max[1]-min[1]-board.board.height)<0.1, '板框尺寸不符');
  const result=Object.create(null);
  for (const node of nodes) {
    const [ref,pkg] = node.name.split('~');
    const p = board.components.find(c => c.designator===ref && c.package===pkg && c.side==='top');
    if (!p || !node.meshes.length || result[pkg]) continue;
    const a=p.rotation*Math.PI/180, cos=Math.cos(a), sin=Math.sin(a);
    const positions=[], indices=[], colors=[];
    for (const id of node.meshes) {
      const mesh=data.meshes[id], xyz=mesh.attributes.position.array;
      const offset=positions.length/3;
      const {min:lo,max:hi}=bounds(mesh);
      // 有些 STEP 子实体没有颜色，按高度和尺寸区分焊脚、塑封和外壳。
      const thin=hi[2]-lo[2]<0.35;
      const fallback = /^J/.test(ref) ? [0.76,0.74,0.65] :
        /^R/.test(ref) && thin && lo[2]>max[2]+0.2 ? [0.025,0.027,0.03] :
        thin || Math.min(hi[0]-lo[0],hi[1]-lo[1]) < 0.65 ? [0.53,0.55,0.58] : [0.035,0.037,0.04];
      const dark = [0.018,0.021,0.025], steel = [0.51,0.54,0.56];
      const tint = /^J/.test(ref) && hi[2]-lo[2]>11 && !pkg.includes('KF243') ? steel : fallback;
      let last;
      // 嘉立创 STEP 常把不同材质合为一个白色实体，按封装的局部坐标区分本体与端子。
      function material(x,y,z) {
        if (z < 0) return steel;
        if (pkg.startsWith('BUZ')) return dark;
        if (pkg.startsWith('CAP-SMD')) return z<1 ? dark : z>9.95 || x< -3 ? steel : [0.075,0.09,0.105];
        if (pkg.startsWith('WIRELM')) return z>1.1 ? (thin ? dark : steel) : [0.015,0.09,0.065];
        if (pkg.startsWith('SOIC')) return Math.abs(y)>1.98 ? steel : dark;
        if (pkg.startsWith('IND-SMD')) return z<.45 ? steel : [0.065,0.071,0.08];
        if (/^C[0-9]/.test(pkg)) return Math.abs(x)>(pkg.startsWith('C06') ? .47 : 1.08) ? steel : [.49,.295,.13];
        if (/^D/.test(ref)) {
          const length=Math.max(hi[0]-lo[0],hi[1]-lo[1]);
          return Math.abs(x)>length*.39 && z<1 || x<-.23*length && x>-.33*length ? steel : dark;
        }
        if (/KF243/.test(pkg)) return z>12 ? [.94,.265,.035] : [.055,.17,.125];
        if (pkg.startsWith('TO-252')) return z<.54 ? steel : dark;
        return tint;
      }
      for(let i=0;i<xyz.length;i+=3) {
        const x=xyz[i]-min[0]-p.x, y=xyz[i+1]-min[1]-p.y;
        const u=x*cos+y*sin, v=y*cos-x*sin, z=xyz[i+2]-max[2];
        const color=material(u,v,z);
        if (color!==last) colors.push([positions.length/3,...color]);
        last=color;
        positions.push(round(u),round(v),round(z));
      }
      for(const index of mesh.index.array) indices.push(index+offset);
    }
    assert(positions.every(Number.isFinite) && indices.length%3===0 && indices.every(i=>i>=0&&i<positions.length/3));
    result[pkg]={positions,indices,colors};
  }
  assert(Object.keys(result).length,'没有匹配的封装');
  console.log('封装',Object.keys(result).length);
  for(const b of [board,...(board.other_boards??[])])
    console.log(b.name,b.components.filter(c=>result[c.package]).length,'/',b.components.length);
  fs.writeFileSync(output,JSON.stringify(result));
});
