import { useState } from 'react';
import { App, Button, Input, Popconfirm, Space, Spin, Tag, Upload } from 'antd';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { apiDelete, apiGet, apiPost, apiPut, apiUpload, errorMessage } from '../api/client';
import type { Matching } from '../api/types';

export default function PartResources({id}:{id:number}) {
  const {message}=App.useApp();
  const client=useQueryClient();
  const root=`parts/${id}`;
  const key=['resource-match',id];
  const [code,setCode]=useState('');
  const [busy,setBusy]=useState(false);
  const {data,isLoading,error}=useQuery({queryKey:key,queryFn:()=>apiGet<Matching>(root+'/match'),retry:false});
  async function change(action:()=>Promise<unknown>,image=false){
    setBusy(true);
    try {
      const result=await action();
      if(result)client.setQueryData(key,result);
      else await client.invalidateQueries({queryKey:key});
      if(image)await client.invalidateQueries({queryKey:['part-image',id]});
      message.success('已更新物料资源');
      setCode('');
    } catch(e){message.error(errorMessage(e));} finally{setBusy(false);}
  }
  const pick=(code:string)=>change(()=>apiPut(root+'/match',{code}),true);
  return <div className="part-drawer-section">
    <div className="part-drawer-section-title">图片与 3D 模型</div>
    <Space direction="vertical" style={{width:'100%'}}>
      <Space wrap>
        {isLoading ? <Spin size="small"/> : error ? errorMessage(error) : <><Tag>{data?.source}</Tag>{data?.code}</>}
        <Button size="small" disabled={busy} onClick={()=>change(()=>apiPost(root+'/match'),true)}>重新匹配</Button>
        {data?.code && <Button size="small" type="text" disabled={busy} onClick={()=>pick('')}>取消关联</Button>}
      </Space>
      <Space.Compact style={{width:'100%'}}>
        <Input value={code} placeholder="指定立创料号，不修改原 BOM" onChange={e=>setCode(e.target.value)}/>
        <Button disabled={busy || !/^C\d{1,12}$/i.test(code.trim())} onClick={()=>pick(code)}>关联</Button>
      </Space.Compact>
      {!!data?.candidates.length && <details open={!data.code && data.source==='待确认'}>
        <summary style={{cursor:'pointer'}}>立创候选（{data.candidates.length}）</summary>
        <div style={{maxHeight:230,overflowY:'auto'}}>
          {data.candidates.map(c=><div key={c.code} style={{padding:'8px 0',borderBottom:'1px solid #eee',overflowWrap:'anywhere'}}>
            <Button size="small" style={{float:'right'}} disabled={busy||c.code===data.code} onClick={()=>pick(c.code)}>选用</Button>
            <b>{c.model}</b> · {c.code}
            <div>{c.brand} · {c.package} · {c.reason}</div>
            <small className="muted">{c.description}</small>
          </div>)}
        </div>
      </details>}
      <Space wrap>
        <Upload accept=".stp,.step" showUploadList={false} disabled={busy} beforeUpload={file=>{
          if(file.size>8*1024*1024){message.error('模型最大 8 MB');return false;}
          const form=new FormData();form.append('file',file);
          void change(()=>apiUpload(root+'/step',form,'PUT'));return false;
        }}><Button size="small" disabled={busy}>{data?.uploaded?'替换 STEP':'上传 STEP'}</Button></Upload>
        {data?.uploaded && <Popconfirm title="移除手动上传的模型？" onConfirm={()=>change(()=>apiDelete(root+'/step'))}>
          <Button size="small" danger disabled={busy}>移除模型</Button></Popconfirm>}
        <span className="muted">单颗元件，最大 8 MB。手动模型优先。</span>
      </Space>
    </Space>
  </div>;
}
