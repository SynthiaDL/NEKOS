import { createMemo, createSignal, For, onSettled, Show } from 'solid-js'
import { Icon, type Glyph } from './icons.tsx'
import { boardFetch } from './access.tsx'
import { Brief, freshDraft, needsSample, planOf, type Draft } from './brief.tsx'
import { downloadName, sheetName, sheetTitle as title, purposes, studies, type Mark, type PaintMode, type Sheet, type Thread, type Work, type WorkTask, type Study } from './protocol.ts'

type Mode = 'talk' | PaintMode | 'adopt'
const sections: [Mode,string,Glyph][] = [
  ['talk','讨论','chat'],['trial','试画','brush'],['generate','生成','sparkle'],['adopt','采用','check'],
]
const pressed = (yes:boolean) => yes ? 'true' : 'false'
type Options = {
  board:string; active:()=>Sheet; online:()=>boolean; work:()=>Work
  original:()=>boolean
  select:(source:string, beside:string|null)=>void
  drawer:(open:boolean)=>void
  draw:(tool:'pin'|'rect'|'hand')=>void
  setWork:(next:Work)=>void
  preview:(input:unknown)=>Promise<{prompt:string}>
  inspect:()=>void
  deleteTask:(id:string)=>void
  openBin:()=>void
  post:(url:string,data:unknown)=>Promise<Work>
  focus:(m:Mark)=>void
}
type Confirmation = { mode:'adopt' | PaintMode; source:Sheet; revision:string; form?:Draft; prompt?:string }

export function atelier(p:Options) {
  const [mode,setMode]=createSignal<Mode>('talk')
  const [form,setForm]=createSignal<Draft|null>(null)
  const [message,setMessage]=createSignal('')
  const [busy,setBusy]=createSignal(false)
  const [confirm,setConfirm]=createSignal<Confirmation|null>(null)
  const [values,setValues]=createSignal<number[]>([])
  const [overlay,setOverlay]=createSignal('')
  const [loading,setLoading]=createSignal(false)
  const [layerError,setLayerError]=createSignal('')
  const [mixId,setMixId]=createSignal('')
  const [showBase,setShowBase]=createSignal(false)
  const [showTasks,setShowTasks]=createSignal(false)
  const [stopError,setStopError]=createSignal('')
  const running=(t:WorkTask)=>t.status==='working'||t.status==='cancelling'
  const pending=createMemo(()=>p.work().tasks.filter(running).length)
  let previewToken:string|null=null
  const drafts=new Map<string,Draft>()
  const directions=new Map<string,Study>()
  const key=(mode:PaintMode,id:string,study:Study)=>mode+'/'+id+'/'+study
  function remember(next:Draft){
    drafts.set(key(next.mode,next.source,next.study),next)
    directions.set(next.mode+'/'+next.source,next.study)
  }
  let timer:ReturnType<typeof setTimeout>|undefined
  let preview:AbortController|undefined
  const current=()=>p.work().adoptions.at(-1)?.sheet
  const find=(id:string)=>p.work().sheets.find(s=>s.id===id)!
  const trial=()=>{
    const o=p.active().origin
    return o?.kind==='trial'?o:null
  }
  const mix=()=>mode()!=='talk' && mode()!=='generate' && !form() && trial() && mixId()===p.active().id
  const adjusted=()=>!!mix() && values().some(v=>v!==100)
  const noEffects=()=>values().every(v=>!v)
  const locked=()=>busy() || !p.online()
  const local=()=>form() && (!form()!.whole||form()!.protect)
  const startForm=(kind:PaintMode,s:Sheet,text?:string,regions:Mark[]=[])=>{
    clearMix()
    const study=directions.get(kind+'/'+s.id)??'free'
    const prior=text===undefined?drafts.get(key(kind,s.id,study)):undefined
    const next=prior??freshDraft(kind,s.id,text,regions)
    remember(next)
    setForm(next)
    p.draw(next.whole&&!next.protect?'hand':'rect')
  }
  function update(patch:Partial<Draft>) {
    const f=form()
    if(!f)return
    const prior=patch.study&&drafts.get(key(f.mode,f.source,patch.study))
    const next=prior??{...f,...patch}
    if(prior){
      p.select(f.source,null)
      p.drawer(true)
      p.draw(next.whole&&!next.protect?'hand':'rect')
    }
    remember(next)
    setForm(next)
    setMessage('')
  }
  const clearImage=()=>{
    previewToken=null
    const old=overlay()
    if(old.startsWith('blob:')) URL.revokeObjectURL(old)
    setOverlay('')
  }
  function clearMix(){
    clearTimeout(timer)
    preview?.abort()
    preview=undefined
    clearImage()
    setShowBase(false)
    setLayerError('')
    setLoading(false)
    setMixId('')
    setValues([])
  }
  onSettled(()=>()=>{clearTimeout(timer);preview?.abort();if(overlay().startsWith('blob:'))URL.revokeObjectURL(overlay())})
  function startLayers(s:Sheet) {
    clearMix()
    setForm(null)
    if(s.origin?.kind==='trial'){
      setMixId(s.id)
      setValues(s.origin.layers.map(()=>100))
    }
    p.draw('hand')
  }
  function render(levels:number[]) {
    const t=trial()
    if(!t)return
    const source=p.active().id
    setShowBase(false)
    if(!p.original())p.select(source,null)
    clearTimeout(timer)
    preview?.abort()
    clearImage()
    setValues(levels)
    setLayerError('')
    setLoading(false)
    if (levels.every(v=>v===100))return
    if (levels.every(v=>!v)) {setOverlay('/image/'+t.source);return}
    const controller=new AbortController()
    preview=controller
    setLoading(true)
    timer=setTimeout(async()=>{
      try{
        const res=await boardFetch('/mix',{method:'POST',headers:{'content-type':'application/json','x-board':p.board},
          body:JSON.stringify({source,levels}),signal:controller.signal})
        if(!res.ok)throw Error('本地合成未完成，请检查 GIMP 配置后重试。')
        const data=await res.blob()
        if(!controller.signal.aborted){
          previewToken=res.headers.get('X-Preview')
          setOverlay(URL.createObjectURL(data))
        }
      }catch(e){ if(!controller.signal.aborted)setLayerError((e as Error).message) }
      finally{if(!controller.signal.aborted)setLoading(false)}
    },200)
  }

  function enter(next:Mode, source=p.active()) {
    setMessage('')
    setShowBase(false)
    setMode(next)
    if(next==='talk'){
      clearMix();setForm(null);p.draw('pin')
    } else {
      const keep=source.id===mixId() && !form() && (next==='adopt'||next==='trial')
      p.select(source.id,null)
      if (!keep) {
        if (!source.reference && (next==='generate'||(next==='trial'&&source.origin?.kind!=='trial')))
          startForm(next,source)
        else startLayers(source)
      }
    }
    p.drawer(true)
  }
  function switchSheet(s:Sheet) {
    if(mode()==='talk')return
    if(s.id!==p.active().id)enter(mode(),s)
  }
  function reconcile(available:Set<string>,fallback:Sheet) {
    setConfirm(null)
    for(const [k,f] of drafts){
      if(!available.has(f.source))drafts.delete(k)
      else if(f.refs.some(r=>!available.has(r.id)))drafts.set(k,{...f,refs:f.refs.filter(r=>available.has(r.id))})
    }
    const currentForm=form()
    if(!available.has(p.active().id)){
      clearMix();setForm(null);setMode('talk');p.draw('pin')
      p.select(fallback.id,null)
    }else if(currentForm)setForm(drafts.get(key(currentForm.mode,currentForm.source,currentForm.study))??null)
  }
  function useNote(note:Thread, kind: PaintMode) {
    const id=note.mark.image.split('-')[0]
    const s=find(id)
    if(!s || s.reference)return
    const m=note.mark
    const regions=m.image===id && m.width>1 && m.height>1 ? [m] : []
    enter(kind,s)
    startForm(kind,s,note.answer?.text??note.text,regions)
  }
  function mark(m:Mark) {
    if(!local() || m.image!==form()?.source || m.width<2 || m.height<2) {
      setMessage('请在左侧底稿原画上拖出一个矩形。')
    } else if(form()!.protect)update({retained:[...form()!.retained,m]})
    else update({regions:[...form()!.regions,m]})
    p.drawer(true)
  }

  async function apply(url:string,body:unknown) {
    if(busy())return
    setBusy(true);setMessage('');setStopError('')
    try{
      const state=await p.post(url,body)
      p.setWork(state)
      if(url==='/adopt')setMessage('已设为当前底稿。可以随时改选旧版。')
    }catch(e){
      if(url==='/stop')setStopError((e as Error).message)
      else setMessage((e as Error).message)
    }
    finally{setBusy(false)}
  }
  async function showConfirm() {
    const action=mode()
    if(action==='talk'||locked())return
    const q:Confirmation={mode:action,source:p.active(),revision:p.work().revision,form:form()??undefined}
    if(q.form){
      setBusy(true);setMessage('')
      try{
        const {prompt}=await p.preview(planOf(q.form))
        if(q.form!==form()||p.active().id!==q.source.id||mode()!==action)return
        q.prompt=prompt
      }catch(e){setMessage((e as Error).message);return}
      finally{setBusy(false)}
    }
    setConfirm(q)
  }
  function accept(q:Confirmation) {
    if(confirm()!==q||locked())return
    setConfirm(null)
    const common={source:q.source.id,revision:q.revision,confirmed:true}
    if(q.mode==='adopt')return apply('/adopt',common)
    return apply('/create',{...common,request:crypto.randomUUID(),...planOf(q.form!),previewText:q.prompt})
  }
  function explore(s:Sheet,study:Study,example?:Sheet) {
    const prior=drafts.get(key('generate',s.id,study))
    const d=prior?.study===study?prior:freshDraft('generate',s.id)
    const refs=example&&example.id!==s.id?[...d.refs.filter(r=>r.id!==example.id),{id:example.id,purpose:'expression' as const}]:d.refs
    remember({...d,study,refs})
    enter('generate',s)
    p.drawer(true)
  }
  function saveMix() {
    return apply('/create',{revision:p.work().revision,request:crypto.randomUUID(),source:p.active().id,
      mode:'mix',levels:values(),preview:previewToken,confirmed:true})
  }
  function gotoVersion(id:string, next:Mode) {
    setShowTasks(false)
    enter(next,find(id))
    p.drawer(false)
  }
  function LayerPanel(){
    const t=()=>trial()!
    const solo=(i:number)=>render(t().layers.map((_,j)=>i===j?100:0))
    const set=(i:number,value:number)=>render(values().map((v,j)=>i===j?value:v))
    return <div class="layer-controls">
      <div class="art-row"><h3>效果图层 · {t().layers.length}</h3>
        <button onClick={()=>render(t().layers.map(()=>100))}>恢复试画</button></div>
      <p class="minor">关闭、半量或原强度。仅在本机合成。</p>
      <For each={t().layers}>{(l,i)=><div class="effect">
        <div class="art-row">
          <label><input type="checkbox" checked={values()[i()]>0} onChange={e=>set(i(),e.currentTarget.checked?100:0)}/>{l.name}</label>
          <button onClick={()=>solo(i())}>单看</button>
        </div>
        <div class="art-row">
          <input type="range" min="0" max="100" step="50" aria-label={l.name+'强度'} value={values()[i()]}
            onInput={e=>set(i(),e.currentTarget.valueAsNumber)}/>
          <output>{values()[i()]}%</output>
        </div>
      </div>}</For>
      <Show when={loading()}><p role="status">正在本地合成，画布暂时显示完整试画…</p></Show>
      <Show when={layerError()}><p role="alert" class="error">{layerError()}<button onClick={()=>render(values())}>重试</button></p></Show>
      <div class="layer-actions">
        <button onClick={()=>{setShowBase(false);p.select(p.active().id,t().source);p.drawer(false)}}>对照底稿</button>
        <button onClick={()=>{if(!p.original())p.select(p.active().id,null);setShowBase(!showBase());p.drawer(false)}}>{showBase()?'返回组合':'看底稿'}</button>
      </div>
      <Show when={t().scope.kind==='local'}>
        <button class="wide" onClick={()=>{
          const scope=t().scope
          if(scope.kind==='local')p.focus({...scope.regions[0],image:p.active().id})
          p.drawer(false)
        }}><Icon name="target" size={15}/>放大修改区域</button>
      </Show>
      <Show when={adjusted()}>
        <button class="primary wide" disabled={locked()||!overlay()||showBase()||noEffects()} onClick={saveMix}>保存组合为新版本</button>
        <p class="minor">{noEffects()?'已关闭全部效果，可以直接选择来源底稿。':'保存后可以讨论、预览实机或采用这个组合。'}</p>
      </Show>
      <Show when={mode()==='trial'&&!adjusted()}>
        <button class="wide" onClick={()=>{p.select(p.active().id,null);startForm('trial',p.active())}}>基于此稿再试画</button>
      </Show>
    </div>
  }

  function Make(){
    const chosen=()=>form()!
    const hasRect=()=>!!chosen().regions.length
    const siblings=()=>p.work().sheets.filter(s=>s.origin?.source===p.active().id && s.origin.kind==='trial')
    return <>
      <Brief form={chosen()} sheets={p.work().sheets} change={update}
        focus={r=>{p.focus(r);p.drawer(false)}}
        tool={(protect,whole)=>{
          p.select(chosen().source,null)
          p.draw(whole&&!protect?'hand':'rect')
          p.drawer(whole&&!protect)
        }}/>
      <p class="minor">{chosen().mode==='trial'?'Astra 在 GIMP 副本上绘制独立图层，禁用 ImageGen。':'允许 Astra 使用 ImageGen 和 GIMP，保留一幅新的透明原画。'}</p>
      <button class="primary wide" disabled={locked()||needsSample(chosen())||!chosen().text.trim()||(!chosen().whole&&!hasRect())} onClick={showConfirm}>
        {chosen().mode==='trial'?'确认试画范围':'确认生成范围'}<Icon name="right" size={16}/></button>
      <Show when={chosen().mode==='trial' && siblings().length}>
        <h3>同一底稿的试画</h3>
        <For each={siblings()}>{s=><button class="jump" onClick={()=>gotoVersion(s.id,'trial')}>
          <Icon name="layers"/><span>调节已有试画 · {s.id.toUpperCase()}</span><Icon name="right" size={14}/></button>}</For>
      </Show>
    </>
  }

  function Adopt(){
    const s=()=>p.active()
    return <>
      <Show when={mix() && adjusted()}>
        <div class="callout">当前组合尚未保存。先保存版本，便可将它选作底稿。</div>
        <LayerPanel/>
      </Show>
      <Show when={!adjusted()}>
        <div class="pick-preview"><img src={'/image/'+s().id} alt={sheetName(s())}/></div>
        <Show when={s().origin} keyed>{o=>
          <div class="origin"><h3>版本来源</h3><p>{o.kind==='direct'?
            o.source.toUpperCase()+' 的第 '+o.index+' 张生图直出，保留原始 PNG。':o.goal}</p>
            <button onClick={()=>{p.select(s().id,o.source);p.drawer(false)}}><Icon name="pair" size={15}/>对照 {title(find(o.source))}</button>
            {o.kind==='mix' && <p>各层强度 · {o.levels.join('% / ')}%</p>}
          </div>
        }</Show>
        <p class="minor">下次打开时使用这版底稿。原稿、旧版和讨论都会保留。采用不授予发布许可。</p>
        <button class="primary wide" disabled={locked()||current()===s().id} onClick={showConfirm}>
          <Icon name="check"/>{current()===s().id?'正在使用这版':'采用为当前稿'}</button>
        <div class="layer-actions">
          <a download={downloadName(s(),'png')} href={'/image/'+s().id}>下载 PNG</a>
          <Show when={s().origin} keyed>{o=>
            <Show when={o.kind!=='direct'}>
              <a download href={'/master/'+(o.kind==='mix'?o.source:s().id)}>{o.kind==='mix'?'来源母版 XCF':'下载 XCF'}</a>
            </Show>
          }</Show>
        </div>
        <Show when={p.work().adoptions.length}><h3>采用记录</h3>
          <For each={p.work().adoptions.slice().reverse()}>{item=>
            <button class="past" onClick={()=>gotoVersion(item.sheet,'adopt')}>{title(find(item.sheet))}
              <small>{new Date(item.time).toLocaleString('zh-CN')}</small></button>
          }</For>
        </Show>
      </Show>
    </>
  }

  function Modal({q}:{q:Confirmation}){
    let dialog!:HTMLDialogElement
    const leave=()=>setConfirm(null)
    const name=q.mode==='trial'?'试画':q.mode==='generate'?'生成':'采用'
    onSettled(()=>{dialog.showModal();return ()=>dialog.close()})
    return <dialog class="confirm" aria-label={'确认'+name} ref={dialog} onCancel={leave}>
      <div class="chatTitle"><h2>确认{name}</h2><button aria-label="返回编辑" onClick={leave}><Icon name="close"/></button></div>
      <div class="materials">
        <div class="art-row"><b>{title(q.source)}</b><small>{q.source.width} × {q.source.height}</small></div>
        <Show when={q.form} keyed fallback={<p>将这版设为当前工作底稿。之前的版本可以再次选择。</p>}>{f=>
          <>
            <h3>{studies[f.study]} · 创作目标</h3>
            <div class="excerpt">{f.text}</div>
            <Show when={f.scene.trim()}><h3>表演情境</h3><div class="excerpt">{f.scene}</div></Show>
            <Show when={f.style.trim()}><h3>美术标准</h3><div class="excerpt">{f.style}</div></Show>
            <h3>{f.whole?'修改整幅副本':'仅允许修改以下 '+f.regions.length+' 个区域'}</h3>
            <div class="scope-picture"><img src={'/image/'+q.source.id} alt="授权预览"/>
              <For each={[...(f.whole?[]:f.regions),...f.retained]}>{r=><span class={f.retained.includes(r)?'reserved':''} style={{
                left:r.left/q.source.width*100+'%',top:r.top/q.source.height*100+'%',
                width:r.width/q.source.width*100+'%',height:r.height/q.source.height*100+'%'}}/>}</For>
            </div>
            <Show when={f.retained.length}><b>青色保留区 × {f.retained.length}，其中每个像素都须保持原样。</b></Show>
            <Show when={f.contour}><p>保持画布尺寸与 50% 透明轮廓。</p></Show>
            <h3>发送顺序 · 1 为底稿 {q.source.id.toUpperCase()}</h3>
            <For each={f.refs}>{(r,i)=><div class="art-row reference-detail">
              <img src={'/image/'+r.id} alt=""/><div>{i()+2} · {title(find(r.id))} · {purposes[r.purpose]}
                <Show when={r.note}><div>{r.note}</div></Show></div></div>}</For>
            <details><summary>查看发送给工作室的完整委托</summary><pre>{q.prompt}</pre></details>
          </>
        }</Show>
      </div>
      <footer><small>{q.mode==='adopt'?'只更换本地底稿，不调用模型或发布作品。':
        '请确认素材使用与发送授权。一次独立 Codex 任务，消耗模型额度。'+
        (q.mode==='trial'?'只启用 GIMP。':'可使用 ImageGen，可能额外消耗生图额度。')}</small>
        <div class="actions"><button onClick={leave}>返回</button>
          <button class="primary" disabled={locked()} onClick={()=>accept(q)}>{q.mode==='adopt'?'确认采用':'发送并'+name}</button>
        </div>
      </footer>
    </dialog>
  }

  function Status(){
    const count=()=>p.work().tasks.length+p.work().past.length
    return <Show when={count()}>
      <button class="task-toggle" aria-label="创作任务" aria-haspopup="dialog" onClick={()=>{setStopError('');setShowTasks(true)}}>
        <Show when={pending()} fallback={<Icon name="layers" size={15}/>}><i class="spinning"/></Show>
        任务 <span aria-live="polite">{pending()?pending()+' 项进行中':count()}</span>
      </button>
    </Show>
  }
  function TaskList(){
    let dialog!:HTMLDialogElement
    const close=()=>setShowTasks(false)
    const [onlyActive,setOnlyActive]=createSignal(false)
    const list=createMemo(()=>[...p.work().past,...p.work().tasks].filter(t=>!onlyActive()||running(t)).reverse())
    const exists=(id?:string)=>!!id&&!!find(id)
    const labels={trial:'试画',generate:'生成',mix:'保存组合'}
    onSettled(()=>{dialog.showModal();return ()=>dialog.close()})
    return <dialog class="confirm task-dialog" aria-label="创作任务" ref={dialog} onCancel={close}>
      <div class="chatTitle">
        <h2>创作任务<small>{p.work().tasks.length+p.work().past.length}</small></h2>
        <button class="bin-button" onClick={p.openBin}>回收站</button>
        <button class="filter" aria-pressed={pressed(onlyActive())} onClick={()=>setOnlyActive(!onlyActive())}>
          {onlyActive()?'查看全部':'只看进行中 · '+pending()}
        </button>
        <button aria-label="关闭任务列表" onClick={close}><Icon name="close"/></button>
      </div>
      <Show when={stopError()}><p class="error" role="alert">{stopError()}</p></Show>
      <div class="task-list">
        <For each={list()} fallback={<p>{onlyActive()?'没有进行中的任务。':'没有任务。'}</p>}>{t=>
          <section class="art-task" data-status={t.status} aria-label={'任务 '+t.number}>
            <Show when={exists(t.result)||exists(t.source)} fallback={<div class="empty-thumb">已删除</div>}>
              <img loading="lazy" src={'/image/'+(exists(t.result)?t.result:t.source)} alt=""/>
            </Show>
            <div>
              <h3>#{t.number}　{labels[t.mode]} · {t.source.toUpperCase()}</h3>
              <div class="task-goal">{t.goal}</div>
              <div class="task-progress" role="status">
                <Show when={running(t)}><i class="spinning"/></Show>{t.message}
              </div>
            </div>
            <Show when={t.status==='working'}>
              <button disabled={locked()} onClick={()=>apply('/stop',{id:t.id})}>取消任务</button>
            </Show>
            <Show when={!running(t)}><div class="task-links">
              <Show when={t.result} keyed>{id=>
                <Show when={exists(id)} fallback={<span class="missing">版本已删除</span>}>
                  <button class="open-result" onClick={()=>gotoVersion(id,t.mode==='trial'?'trial':'adopt')}>查看 {id.toUpperCase()}</button>
                </Show>
              }</Show>
              <button class="remove-item" title="删除任务" aria-label={'删除任务 '+t.number}
                disabled={locked()} onClick={()=>p.deleteTask(t.id)}><Icon name="trash" size={16}/></button>
            </div></Show>
          </section>
        }</For>
      </div>
    </dialog>
  }
  function Side(){
    return <>
      <div class="chatTitle"><h2>{mode()==='trial'?'分层试画':mode()==='generate'?'生成新稿':'选择底稿'}</h2>
        <div class="narrow discussion-toggle"><Status/><button onClick={()=>p.drawer(false)} aria-label="回到画布"><Icon name="close"/></button></div>
      </div>
      <div class="making">
        <Show when={message()}><p class="callout" role="status">{message()}</p></Show>
        <Show when={!p.active().reference} fallback={<>
          <p class="minor">参考图只能作为创作依据。请从试稿版本中选择底稿。</p>
          <button class="jump" onClick={()=>gotoVersion(current()??p.work().sheets[0].id,mode())}>查看底稿</button>
        </>}>
          <div class="source"><strong>{title(p.active())}</strong>
            <button class="open-judging" onClick={p.inspect}><Icon name="eye" size={15}/>评看与标注</button>
          </div>
          <Show when={mode()==='adopt'} fallback={
            <Show when={mix()} fallback={<Show when={form()}><Make/></Show>}><LayerPanel/></Show>
          }><Adopt/></Show>
        </Show>
      </div>
    </>
  }
  function Tabs(){
    return <nav aria-label="工作模式" class="art-modes">
      <For each={sections}>{([id,label,icon])=>
        <button aria-pressed={pressed(mode()===id)} onClick={()=>{if(mode()===id)p.drawer(true);else enter(id)}}>
          <Icon name={icon} size={16}/>{label}
        </button>
      }</For>
    </nav>
  }
  function Dialog(){return <>
    <Show when={confirm()} keyed>{q=><Modal q={q}/>}</Show>
    <Show when={showTasks()}><TaskList/></Show>
  </>}
  const display=()=>mix()?(showBase()?'/image/'+trial()!.source:overlay()):''
  return {Tabs,Side,Dialog,Status,mode,enter,explore,local,current,mark,useNote,switchSheet,display,reconcile,
    areas:()=>form()?.whole?[]:form()?.regions??[],retained:()=>form()?.retained??[],modal:()=>!!confirm()||showTasks(),busy,adjusted,showBase}
}
