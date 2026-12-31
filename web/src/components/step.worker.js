// STEP 解析留在独立 Worker，关闭预览或超时即可终止。
let engine;
self.onmessage = async ({data:{js,wasm,bytes,id}}) => {
  try {
    if (!engine) {
      importScripts(js);
      engine = self.occtimportjs({locateFile:()=>wasm});
    }
    const model=(await engine).ReadStepFile(bytes,{linearUnit:'millimeter',linearDeflectionType:'absolute_value',linearDeflection:.035,angularDeflection:.35});
    if(!model.success) throw Error();
    const positions=[],indices=[],colors=[];
    for (const m of model.meshes) {
      const xyz=m.attributes.position.array;
      const offset=positions.length/3;
      if(positions.length+xyz.length>1500000 || indices.length+m.index.array.length>1800000) throw Error();
      colors.push([offset,...(m.color??[.36,.38,.41]).slice(0,3)]);
      for(const n of xyz){if(!Number.isFinite(n)||Math.abs(n)>1000)throw Error();positions.push(n)}
      for(const n of m.index.array)indices.push(n+offset);
    }
    if(!indices.length)throw Error();
    self.postMessage({id,mesh:{positions,indices,colors}});
  } catch {self.postMessage({id});}
};
