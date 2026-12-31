import type { CustomFilterDisplayProps } from 'ag-grid-react';
import type { DoesFilterPassParams } from 'ag-grid-community';
import { Button, Checkbox, Input } from 'antd';
import type { BomItem } from '../../api/types';

type Choices = { text: string; selected: string[] };
function matches(value:string, text:string) {
  return value.toLowerCase().includes(text.trim().toLowerCase());
}
function ChoiceFilter({ api, column, model, onModelChange, getValue }: CustomFilterDisplayProps<BomItem, unknown, Choices>) {
  const values = new Set<string>();
  api.forEachLeafNode(node => values.add(getValue(node) ?? ''));
  const {text,selected} = model ?? {text:'',selected:[]};
  const update = (text:string,selected:string[]) => onModelChange(text || selected.length ? {text,selected} : null);
  return <div style={{padding:12,maxWidth:300}}>
    {column.getColId() !== 'category' && <Input allowClear placeholder="输入关键词筛选" value={text}
      onChange={e=>update(e.target.value,selected)} />}
    <Button type="link" size="small" onClick={()=>onModelChange(null)}>清除筛选</Button>
    <div style={{maxHeight:'42vh',overflow:'auto'}}>
      {[...values].filter(v=>matches(v,text)||selected.includes(v)).sort((a,b)=>a.localeCompare(b,'zh-CN',{numeric:true})).map(value =>
        <div key={value}><Checkbox checked={selected.includes(value)} onChange={e=>
          update(text,e.target.checked ? [...selected,value] : selected.filter(v=>v!==value))
        }>{value || '（空白）'}</Checkbox></div>)}
    </div>
  </div>;
}

export const choiceFilter = {
  component: ChoiceFilter,
  doesFilterPass: ({model,handlerParams,node}:DoesFilterPassParams<BomItem,unknown,Choices>) => {
    const value = handlerParams.getValue(node) ?? '';
    return matches(value,model.text) && (!model.selected.length || model.selected.includes(value));
  },
};
