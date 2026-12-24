import { For, Show, createSignal } from 'solid-js'
import { sheetName, sheetTitle, studies, purposes, type Direction, type Mark, type PaintMode, type Reference, type Sheet, type Study } from './protocol.ts'
import { Icon } from './icons.tsx'

export type Draft = {
  mode:PaintMode; source:string; regions:Mark[]; whole:boolean; text:string
  study:Study; scene:string; style:string; refs:Reference[]
  protect:boolean; retained:Mark[]; contour:boolean
}
export function freshDraft(mode:PaintMode,source:string,text='',regions:Mark[]=[]):Draft {
  return {source,mode,text,regions,whole:false,study:'free',scene:'',style:'',refs:[],protect:false,retained:[],contour:false}
}
export function planOf(f:Draft) {
  const rect=({left,top,width,height}:Mark)=>({left,top,width,height})
  const scope={...(f.whole?{kind:'whole'}:{kind:'local',regions:f.regions.map(rect)}),
    ...(f.retained.length?{protected:f.retained.map(rect)}:{}),...(f.contour?{keepContour:true}:{})}
  const direction:Direction={study:f.study,
    references:f.refs.map(({id,purpose,note})=>({id,purpose,...(note?.trim()?{note:note.trim()}:{})})),
    ...(f.scene.trim()?{scene:f.scene.trim()}:{}),...(f.style.trim()?{style:f.style.trim()}:{})}
  return {mode:f.mode,source:f.source,scope,goal:f.text.trim(),refs:f.refs.map(r=>r.id),direction}
}

const hints:Record<Study,string>={
  free:'想改什么、保留什么？可以只写一句情境。',
  pose:'她认出了门口的人，身体会怎么回应？',
  expression:'她刚听见什么，正要说什么？让画师决定细节。',
  combination:'在这版姿势上，她的表情和动作一起传达什么？',
}
const types=Object.keys(studies) as Study[]
const roles=Object.keys(purposes) as Reference['purpose'][]
const selected=(v:boolean)=>v?'true':'false'
export function needsSample(f:Draft){
  return f.study==='combination'&&!f.refs.some(v=>v.purpose==='pose'||v.purpose==='expression')
}

export function Brief(p:{
  form:Draft; sheets:Sheet[]; change:(patch:Partial<Draft>)=>void
  tool:(protect:boolean,whole:boolean)=>void; focus:(m:Mark)=>void
}) {
  const f=()=>p.form
  const [sample,setSample]=createSignal('')
  const refs=()=>f().refs
  const chosen=(id:string)=>refs().find(v=>v.id===id)
  const remove=(id:string)=>p.change({refs:refs().filter(v=>v.id!==id)})
  const edit=(id:string,patch:Partial<Reference>)=>p.change({refs:refs().map(v=>v.id===id?{...v,...patch}:v)})
  const available=()=>p.sheets.filter(s=>!s.reference&&s.id!==f().source&&!chosen(s.id))
  const lastStandard=()=>p.sheets.findLast(s=>!!s.origin?.direction?.style)?.origin?.direction?.style
  const protect=(protect:boolean,whole=f().whole)=>{
    p.change({protect,whole})
    p.tool(protect,whole)
  }
  function boxes(keep:boolean){
    const list=()=>keep?f().retained:f().regions
    return <For each={list()}>{(r,i)=><div class="art-row region-row">
      <button onClick={()=>p.focus(r)}><Icon name="target" size={15}/>{keep?'保留':'修改'} {i()+1} · {r.width} × {r.height}</button>
      <button aria-label={'删除'+(keep?'保留区':'区域')+' '+(i()+1)} onClick={()=>{
        const next=list().filter(v=>v!==r)
        p.change(keep?{retained:next}:{regions:next})
      }}><Icon name="close" size={14}/></button>
    </div>}</For>
  }
  return <>
    <div class="brief-kinds" role="group" aria-label="探索方向">
      <For each={types}>{id=><button aria-pressed={selected(f().study===id)} onClick={()=>p.change({study:id})}>
        {id==='free'?'自由':id==='combination'?'组合':studies[id]}
      </button>}</For>
    </div>
    <h3>{f().study==='free'?'创作目标':'想让观众看到什么？'}</h3>
    <textarea class="paint-goal" maxlength={4000} aria-label="创作目标" value={f().text}
      onInput={e=>p.change({text:e.currentTarget.value})} placeholder={hints[f().study]}/>
    <Show when={f().study!=='free'}>
      <p class="minor">{f().study==='pose'?'想固定脸部时，可以画一个保留区。':
        f().study==='expression'?'建议在原画上框选表情区域，保留姿势。':
        '用当前版本作底稿，另选一幅动作或表情参考，生成新的组合稿。'}</p>
    </Show>
    <details class="writing" open={!!(f().scene||f().style)}>
      <summary>表演情境与美术标准 <small>可选</small></summary>
      <label>表演情境<textarea maxlength={2000} value={f().scene} placeholder="对谁说话、发生了什么、情绪有多强？"
        onInput={e=>p.change({scene:e.currentTarget.value})}/></label>
      <label>美术标准<textarea maxlength={8000} value={f().style} placeholder="线条、色块、光影或需要保留的画法"
        onInput={e=>p.change({style:e.currentTarget.value})}/></label>
      <Show when={lastStandard()&&!f().style}><button onClick={()=>p.change({style:lastStandard()})}>带入最近使用的标准</button></Show>
    </details>
    <h3>修改范围</h3>
    <div class="scope">
      <button aria-pressed={selected(!f().whole)} onClick={()=>protect(false,false)}>框选局部</button>
      <button aria-pressed={selected(f().whole)} onClick={()=>protect(false,true)}>整幅原画</button>
    </div>
    <Show when={!f().whole} fallback={<p class="minor">允许重画整幅副本，保留区仍受保护。</p>}>
      <p class="minor">{f().regions.length?'只改橙框内的像素，保留区优先。':'在原画上拖出修改区域，可框选多处。'}</p>
      {boxes(false)}
    </Show>
    <div class="protections">
      <button aria-pressed={selected(f().protect)} onClick={()=>protect(!f().protect)}><Icon name="rect" size={15}/>{f().protect?'结束框选保留区':'框选保留区'}</button>
      <label title="逐像素保持透明度在 50% 分界线的同一侧"><input type="checkbox" checked={f().contour}
        onChange={e=>p.change({contour:e.currentTarget.checked})}/>锁定轮廓</label>
    </div>
    <Show when={f().protect||f().retained.length}><p class="minor">青框内的像素完全不变。{f().protect?'正在框选保留区。':''}</p></Show>
    {boxes(true)}
    <Show when={f().contour}><p class="minor">锁住透明度 50% 处的轮廓，不适合移动身体或改变脸廓。</p></Show>
    <h3>参考与用途 <small>{f().study==='combination'?'请选择动作或表情':'可选'}</small></h3>
    <For each={p.sheets.filter(s=>s.reference)}>{s=>
      <label class="ref-choice"><input type="checkbox" checked={!!chosen(s.id)}
        onChange={e=>e.currentTarget.checked?p.change({refs:[...refs(),{id:s.id,purpose:'other'}]}):remove(s.id)}/>
        <img src={'/image/'+s.id} alt=""/>{s.name}</label>
    }</For>
    <Show when={available().length}>
      <div class="sample-add">
        <select aria-label="选择试稿作参考" value={sample()} onChange={e=>setSample(e.currentTarget.value)}>
          <option value="">另选试稿作参考</option>
          <For each={available()}>{s=><option value={s.id}>{sheetTitle(s)}</option>}</For>
        </select>
        <button disabled={!available().some(s=>s.id===sample())} onClick={()=>{
          p.change({refs:[...refs(),{id:sample(),purpose:f().study==='pose'?'pose':'expression'}]})
          setSample('')
        }}>添加</button>
      </div>
    </Show>
    <For each={refs().map(r=>r.id)}>{(id,i)=>
      <div class="ref-brief">
        <div class="art-row"><strong>{i()+2} · {sheetName(p.sheets.find(s=>s.id===id)!)}</strong>
          <button aria-label={'移除参考 '+id} onClick={()=>remove(id)}><Icon name="close" size={14}/></button></div>
        <select aria-label={'参考用途 '+id} value={chosen(id)?.purpose} onChange={e=>edit(id,{purpose:e.currentTarget.value as Reference['purpose']})}>
          <For each={roles}>{role=><option value={role}>{purposes[role]}</option>}</For>
        </select>
        <input type="text" aria-label={'参考说明 '+id} maxlength={500} value={chosen(id)?.note??''} placeholder="可注明只看哪位人物或哪些细节" onInput={e=>edit(id,{note:e.currentTarget.value})}/>
      </div>
    }</For>
    <Show when={needsSample(f())}><p class="minor">请将至少一幅参考的用途选为动作或表情。</p></Show>
  </>
}
