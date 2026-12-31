import type { CustomFilterDisplayProps } from 'ag-grid-react';
import type { DoesFilterPassParams } from 'ag-grid-community';
import { Button, Checkbox } from 'antd';
import type { BomItem } from '../../api/types';

type Choices = string[];
function ChoiceFilter({ api, model, onModelChange, getValue }: CustomFilterDisplayProps<BomItem, unknown, Choices>) {
  const values = new Set<string>();
  api.forEachLeafNode(node => values.add(getValue(node) ?? ''));
  return <div style={{padding:12,maxWidth:300}}>
    <Button type="link" size="small" onClick={()=>onModelChange(null)}>清除筛选</Button>
    <div style={{maxHeight:'42vh',overflow:'auto'}}>
      {[...values].sort((a,b)=>a.localeCompare(b,'zh-CN',{numeric:true})).map(value =>
        <div key={value}><Checkbox checked={model?.includes(value) ?? false} onChange={e=>{
          const next = e.target.checked ? [...(model ?? []),value] : model?.filter(v=>v!==value);
          onModelChange(next?.length ? next : null);
        }}>{value || '（空白）'}</Checkbox></div>)}
    </div>
  </div>;
}

export const choiceFilter = {
  component: ChoiceFilter,
  doesFilterPass: ({model,handlerParams,node}:DoesFilterPassParams<BomItem,unknown,Choices>) =>
    model.includes(handlerParams.getValue(node) ?? ''),
};
