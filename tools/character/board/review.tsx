import { For, Show, createEffect, createMemo, createSignal, onSettled } from 'solid-js'
import { Icon } from './icons.tsx'
import { boardFetch,hasPage } from './access.tsx'
import { Stage, clamp, fit, type Lens } from './stage.tsx'
import { decisions, matchesSheet, modes, papers, purposes, savedDirect, sheetTitle as title, studies,
  type Mark, type PaintMode, type Paper, type Reading, type Sheet, type Study, type Work } from './protocol.ts'
import './review.css'

type ReviewProps = {
  board:string; work:Work; active:string; pair:string|null; paper:Paper; online:boolean; initial:string[]
  close:()=>void; save:(record:Reading & {sheet:string;previous:string|null})=>Promise<string>
  reconcile:(apply:((available:Set<string>)=>void)|undefined)=>void
  open:(sheet:Sheet,mode:'talk'|'adopt'|PaintMode)=>void
  saveDirect:(source:string,index:number,preview:string)=>Promise<Sheet>
  explore:(sheet:Sheet,study:Study,example?:Sheet)=>void
  blindRead:(sheet:Sheet,area:Mark|null,paper:Paper)=>void
}
const pressed=(v:boolean)=>v?'true':'false'
const number=(i:number)=>'候选 '+String(i+1).padStart(2,'0')
const fresh=():Reading=>({pose:'',expression:'',impression:'',decision:'undecided'})
type Edit={previous:string|null; value:Reading}

export function Review(p:ReviewProps){
  let dialog!:HTMLDialogElement
  const versions=createMemo(()=>p.work.sheets.filter(s=>!s.reference))
  const get=(id:string)=>versions().find(s=>s.id===id)!
  const first=get(p.initial[0]??p.active)??versions()[0]
  const related=(s:Sheet)=>{
    const root=s.origin?.source??s.id
    return [s.id,...versions().filter(x=>x.id!==s.id&&x.origin?.source===root).map(x=>x.id)]
  }
  const [ids,setIds]=createSignal(p.initial.length?[...p.initial]:
    p.pair&&get(p.pair)&&p.pair!==first.id?[first.id,p.pair]:related(first))
  const [current,setCurrent]=createSignal(first.id)
  const active=()=>get(current())
  const [view,setView]=createSignal(0)
  const [lens,setLens]=createSignal<Lens>(fit)
  const [paper,setPaper]=createSignal<Paper>(p.paper)
  const [observe,setObserve]=createSignal(false)
  const [area,setArea]=createSignal<Mark|null>(null)
  const [source,setSource]=createSignal(false)
  const [blind,setBlind]=createSignal(false)
  const [picker,setPicker]=createSignal(false)
  const [raw,setRaw]=createSignal(0)
  const [error,setError]=createSignal('')
  const [notice,setNotice]=createSignal('')
  const [busy,setBusy]=createSignal(false)
  const [sample,setSample]=createSignal('')
  const [edits,setEdits]=createSignal<Record<string,Edit>>({})
  const [prompt,setPrompt]=createSignal('')
  const [query,setQuery]=createSignal('')
  const [solo,setSolo]=createSignal(false)
  const [alignment,setAlignment]=createSignal<Record<string,Lens>>({})
  const [align,setAlign]=createSignal(false)
  const frames=(s:Sheet)=>s.origin?.capture?.frames
  const frame=()=>frames(active())?.[raw()-1]
  const directKey=createMemo(()=>frame()?'/direct/'+current()+'/'+raw():'')
  const [preview,setPreview]=createSignal<{key:string;url:string;token:string}|null>(null)
  const [directError,setDirectError]=createSignal('')
  const shown=()=>preview()?.key===directKey()?preview():null
  createEffect(directKey,key=>{
    setPreview(null)
    setDirectError('')
    if(!key)return
    const request=new AbortController()
    let url=''
    async function load(){
      try {
        const res=await boardFetch(key,{headers:{'x-board':p.board},signal:request.signal})
        const token=res.headers.get('X-Preview')
        if(!res.ok||!token)throw Error()
        const image=await res.blob()
        if(request.signal.aborted)return
        url=URL.createObjectURL(image)
        setPreview({key,url,token})
      } catch {
        if(!request.signal.aborted)setDirectError('读取直出失败，请重新选择画面。')
      }
    }
    void load()
    return ()=>{request.abort();if(url)URL.revokeObjectURL(url)}
  })
  const label=(id:string)=>blind()?number(ids().indexOf(id)):title(get(id))
  const filtered=()=>versions().filter(s=>matchesSheet(s,p.work.records[s.id],query()))
  function choose(id:string) {
    setCurrent(id);setError('');setNotice('');setSample('');setPrompt('')
  }
  function select(list:string[]){
    if(!list.length)return
    setIds(list)
    if(!list.includes(current()))choose(list[0])
    if(view()&&list.some(id=>!get(id).views[view()]))setView(0)
    if(raw()&&!list.some(id=>frames(get(id))?.length))setRaw(0)
  }
  function anonymize(){
    if(blind()){
      setBlind(false)
    }else{
      const shuffled=[...ids()]
      for(let i=shuffled.length-1;i>0;i--){
        const j=Math.floor(Math.random()*(i+1))
        ;[shuffled[i],shuffled[j]]=[shuffled[j],shuffled[i]]
      }
      setIds(shuffled);choose(shuffled[0]);setBlind(true)
    }
    setSource(false);setRaw(0);setAlign(false);setPicker(false)
    setNotice('');setError('')
  }
  function leave(){
    if(busy())return
    if(Object.keys(edits()).length&&!window.confirm('关闭会丢失尚未保存的标注。确定关闭？'))return
    p.close()
  }
  const canLeave=()=>!busy()&&(!Object.keys(edits()).length||window.confirm('还有未保存的标注，确定放弃并离开评看？'))
  function next(action:()=>void){
    if(!canLeave())return
    p.close()
    action()
  }
  async function useDirect(mode?:PaintMode|'talk'){
    const candidate=shown()
    if(!candidate||source()||busy()||!p.online||(mode&&!canLeave()))return
    setBusy(true)
    setDirectError('')
    try{
      const sheet=await p.saveDirect(current(),raw(),candidate.token)
      if(mode&&directKey()===candidate.key&&!picker()&&!source()){
        p.close()
        p.open(sheet,mode)
      }
    }catch(e){if(directKey()===candidate.key)setDirectError((e as Error).message)}
    finally{setBusy(false)}
  }
  const saved=()=>p.work.records[current()]
  const entry=()=>edits()[current()]?.value??saved()??fresh()
  function change(patch:Partial<Reading>){
    const target=current(),old=edits()[target]
    const previous=old?old.previous:saved()?.id??null
    setEdits({...edits(),[target]:{previous,value:{...entry(),...patch}}})
    setNotice('');setError('')
  }
  function discard(id:string){
    const next={...edits()};delete next[id];setEdits(next)
    setNotice('');setError('')
  }
  async function save(){
    const id=current(),edit=edits()[id]
    if(!edit||busy())return
    setBusy(true)
    try{
      const previous=await p.save({...edit.value,previous:edit.previous,sheet:id})
      const latest=edits()[id]
      if(latest===edit){
        discard(id)
        if(id===current())setNotice('已保存这版的实际观感')
      }else if(latest){
        setEdits({...edits(),[id]:{...latest,previous}})
        if(id===current())setNotice('已保存上一稿，后续修改还未保存。')
      }
    }catch(e){setError((e as Error).message)}
    finally{setBusy(false)}
  }
  function zoomOn(m:Mark){
    const s=get(m.image)
    setLens({zoom:clamp(.82/Math.max(m.width/s.width,m.height/s.height),1,8),
      x:(m.left+m.width/2)/s.width,y:(m.top+m.height/2)/s.height})
    setObserve(false)
    setArea(m)
  }
  const sourceOff=()=>setSource(false)
  onSettled(()=>{
    p.reconcile(available=>{
      const keep=ids().filter(id=>available.has(id))
      if(keep.length===ids().length)return
      // Keep drafts by version, even when another owner removed one while
      // this page was paused. A restored version keeps its immutable ID.
      const fallback=[...available].find(id=>id.startsWith('v'))!
      const remaining=keep.length?keep:[fallback]
      setIds(remaining)
      if(!available.has(current()))choose(remaining[0])
      setView(0);setRaw(0);setSource(false);setArea(null);setSample('')
      setNotice('有版本已移到回收站。未保存的标注仍留在此页。')
    })
    dialog.showModal()
    dialog.focus()
    const down=(e:KeyboardEvent)=>{
      if(!hasPage()||e.code!=='Space'||blind()||e.isComposing||(e.target as Element)?.closest('input,select,textarea,button,summary'))return
      e.preventDefault();setSource(true)
    }
    const up=(e:KeyboardEvent)=>{if(e.code==='Space')sourceOff()}
    window.addEventListener('keydown',down)
    window.addEventListener('keyup',up)
    window.addEventListener('blur',sourceOff)
    return ()=>{p.reconcile(undefined);dialog.close();window.removeEventListener('keydown',down);window.removeEventListener('keyup',up);window.removeEventListener('blur',sourceOff)}
  })
  function card(id:string){
    const s=()=>get(id)
    const src=()=>source()&&s().origin?get(s().origin!.source):s()
    const img=()=>src().views[view()]
    const seq=()=>raw()&&!source()?raw():0
    const missing=()=>!img()||!!seq()&&!frames(s())?.[seq()-1]
    const selected=()=>!!seq()&&current()===id
    const anchor=()=>id+'/'+seq()
    const custom=()=>!!seq()&&alignment()[anchor()]
    const localLens=()=>custom()||lens()
    const move=(value:Lens)=>{
      if(seq()&&align())setAlignment({...alignment(),[anchor()]:value})
      else setLens(value)
    }
    return <section class="review-card" data-active={String(current()===id)} data-paper={paper()}>
      <button class="review-label" aria-pressed={pressed(current()===id)} onClick={()=>choose(id)}>
        <span>{label(id)}</span>
        <Show when={!blind()}>
          <small>{source()?(s().origin?(s().origin?.kind==='direct'?'来源 ':'底稿 ')+src().id.toUpperCase():'原始稿'):
            seq()?'直出 '+seq()+(custom()?' · 已对齐':''):edits()[id]?'未保存':p.work.records[id]?decisions[p.work.records[id].decision]:''}</small>
        </Show>
      </button>
      <Show when={!missing()} fallback={<div class="no-frame">{seq()?'没有这张直出记录':'没有该预览'}</div>}>
        <Show when={!selected()||shown()} fallback={<div class="no-frame">{directError()||'正在读取直出…'}</div>}>
        <Stage image={img()} label={label(id)} paper={paper()} lens={localLens()} setLens={move}
          replacement={selected()?shown()?.url:seq()?'/direct/'+id+'/'+seq():''}
          areas={[]} tool={observe()&&!seq()&&!source()?'rect':'hand'} draft={null} notes={[]} selected="" visible={false}
          mark={m=>{if(m.width>1&&m.height>1){choose(id);zoomOn(m)}}} open={()=>{}}/>
        </Show>
      </Show>
    </section>
  }
  function Evidence(){
    const s=active()
    const o=s.origin!
    if(o.kind==='direct')return <details class="evidence">
      <summary>直出来源 · {o.source.toUpperCase()} 第 {o.index} 张</summary>
      <p>从原始 PNG 另存，未经过 GIMP 合成。该版本没有独立母版。</p>
    </details>
    const record=async()=>{
      const resp=await boardFetch('/commission/'+s.id,{headers:{'x-board':p.board}})
      if(s.id===current()&&!blind())setPrompt(resp.ok?await resp.text():'没有保存工作室原文')
    }
    return <details class="evidence">
      <summary>来源与委托 · 来自 {o.source.toUpperCase()}</summary>
      <p>{o.direction?studies[o.direction.study]+' · ':''}{o.goal}</p>
      <For each={o.direction?.references}>{r=><p>{r.id.toUpperCase()} · {purposes[r.purpose]} {r.note}</p>}</For>
      <Show when={o.direction?.scene}><p>情境　{o.direction?.scene}</p></Show>
      <Show when={o.direction?.style}><p>美术标准　{o.direction?.style}</p></Show>
      <p>改动 {o.changed.toLocaleString()} 像素</p>
      <Show when={o.delta} keyed>{d=><>
        <p>跨过 50% 透明度分界的像素　{d.contour.toLocaleString()}</p>
        <button onClick={()=>{setRaw(0);setView(0);zoomOn({...d.bounds,image:s.id})}}>定位改动区域</button>
      </>}</Show>
      <Show when={o.kind==='generate'}>
        <p>{o.capture?'生图 '+o.capture.calls+' 次 · 留存 '+o.capture.frames.length+' 张':'没有直出记录'}</p>
        <For each={o.capture?.frames}>{(frame,i)=>
          <button onClick={()=>{setView(0);setRaw(i()+1);setObserve(false)}}>直出 {i()+1} · {frame.imports.length?'导入顺序 '+frame.imports.join('、'):'未导入'}</button>
        }</For>
      </Show>
      <Show when={o.direction}><button onClick={()=>void record().catch(()=>setError('读取委托失败'))}>查看工作室原文</button></Show>
      <Show when={prompt()}><pre>{prompt()}</pre></Show>
    </details>
  }
  const choiceIds=Object.keys(decisions) as Reading['decision'][]
  const directCount=()=>ids().reduce((n,id)=>Math.max(n,frames(get(id))?.length??0),0)
  const displayView=(n:number)=>{
    setRaw(0);setAlign(false);setObserve(false)
    if(n!==view())setLens(fit)
    setView(n)
  }
  function toolZoom(scale:number){
    const z=clamp(lens().zoom*scale,1,8)
    setLens(z===1?fit:{...lens(),zoom:z})
  }
  function DirectPanel(){
    const existing=()=>savedDirect(versions(),current(),raw())
    const locked=()=>!shown()||source()||busy()||!p.online
    return <section class="direct-panel">
      <Show when={frame()} fallback={<p>此版本没有第 {raw()} 张直出。请选择其他图名或切回成稿。</p>}>{item=><>
        <div class="direct-meta">
          <b>直出 {raw()} / {frames(active())?.length}</b>
          <span>{item().width} × {item().height} PNG</span>
        </div>
        <Show when={(frames(active())?.length??0)>1}>
          <select aria-label="选择这版的直出" value={raw()} onChange={e=>setRaw(Number(e.currentTarget.value))}>
            <For each={frames(active())}>{(f,i)=><option value={i()+1}>
              直出 {i()+1} · {f.imports.length?'导入顺序 '+f.imports.join('、'):'未导入'}
            </option>}</For>
          </select>
        </Show>
        <p>保留生图原件和现有成稿。直出可能改变了上一轮的保护区，继续编辑时请重新选区。</p>
        <Show when={existing()} fallback={
          <button class="primary" disabled={locked()} onClick={()=>useDirect()}><Icon name="layers" size={16}/>另存为立绘版本</button>
        }>{copy=><>
          <p class="saved" role="status">已另存为 {title(copy())}</p>
          <button class="primary" disabled={locked()} onClick={()=>useDirect('talk')}>打开已存版本 {copy().id.toUpperCase()}</button>
        </>}</Show>
        <button class="outline-button" disabled={locked()} onClick={()=>useDirect('trial')}><Icon name="brush" size={16}/>基于直出试画</button>
        <button class="outline-button" disabled={locked()} onClick={()=>useDirect('generate')}><Icon name="sparkle" size={16}/>基于直出生成</button>
        <Show when={busy()}><p role="status">正在核对原图并准备预览…</p></Show>
        <Show when={directError()}><p class="error" role="alert">{directError()}</p></Show>
        <p class="quiet">{existing()?'试画和生成沿用已存版本。':'试画和生成会先另存为新版本。'}确认委托后才会调用模型，不会自动采用。</p>
      </>}</Show>
      <button class="back-result" onClick={()=>displayView(0)}><Icon name="left" size={16}/>返回成稿</button>
    </section>
  }
  return <dialog class="review" ref={dialog} aria-label="评看与标注" onCancel={e=>{e.preventDefault();leave()}}
    onClick={e=>{if(e.detail>0&&document.activeElement instanceof HTMLButtonElement&&dialog.contains(document.activeElement))dialog.focus()}}>
    <div class="review-top">
      <h2><Icon name="eye"/>组合评看<small>{ids().length}</small></h2>
      <Show when={!blind()}>
        <button aria-pressed={pressed(picker())} onClick={()=>setPicker(!picker())}>选择版本</button>
      </Show>
      <button aria-pressed={pressed(blind())} disabled={!blind()&&ids().length<2}
        onClick={anonymize}>{blind()?'揭晓来源':'匿名评看'}</button>
      <button aria-label="关闭评看" onClick={leave}><Icon name="close"/></button>
    </div>
    <Show when={picker()}>
      <div class="version-picker">
        <div class="pick-tools">
          <input type="search" aria-label="筛选试稿" placeholder="按名称、图号、动作或观感筛选" value={query()} onInput={e=>setQuery(e.currentTarget.value)}/>
          <button onClick={()=>select([current()])}>仅选当前</button>
          <button onClick={()=>select(related(active()))}>同底稿</button>
          <button onClick={()=>select(filtered().map(s=>s.id))}>选择匹配项</button>
          <button class="primary" onClick={()=>setPicker(false)}>开始评看</button>
        </div>
        <div class="pick-list">
          <For each={filtered()}>{s=><label>
            <input type="checkbox" checked={ids().includes(s.id)} disabled={ids().length===1&&ids()[0]===s.id}
              onChange={e=>select(e.currentTarget.checked?[...ids(),s.id]:ids().filter(k=>k!==s.id))}/>
            <img src={'/image/'+s.id} alt=""/><span>{title(s)}
              <small>{p.work.records[s.id]?.expression||p.work.records[s.id]?.pose}</small></span>
          </label>}</For>
        </div>
      </div>
    </Show>
    <div class="review-body">
      <div class="watch">
        <div class="watch-tools">
          <select aria-label="评看画面" value={raw()?'raw'+raw():String(view())}
            onChange={e=>{
              const val=e.currentTarget.value
              if(val.startsWith('raw')){setView(0);setObserve(false);setRaw(Number(val.slice(3)))}
              else displayView(Number(val))
            }}>
            <For each={modes}>{(name,i)=><option value={i()} disabled={i()>0&&ids().some(id=>!get(id).views[i()])}>{i()===0?'成稿原画':name}</option>}</For>
            <For each={blind()?[]:Array.from({length:directCount()},(_,i)=>i+1)}>{n=><option value={'raw'+n}>直出 {n}</option>}</For>
          </select>
          <button disabled={!!view()||!!raw()} aria-pressed={pressed(observe())} onClick={()=>setObserve(!observe())}><Icon name="rect" size={15}/>观察区</button>
          <button aria-label="评看缩小" onClick={()=>toolZoom(.8)}><Icon name="minus"/></button>
          <button class="zoom-readout" aria-label="评看复位" onClick={()=>{setLens(fit);setAlignment({});setArea(null)}}>{Math.round(lens().zoom*100)}%</button>
          <button aria-label="评看放大" onClick={()=>toolZoom(1.25)}><Icon name="plus"/></button>
          <select aria-label="评看底色" value={paper()} onChange={e=>setPaper(e.currentTarget.value as Paper)}>
            <For each={Object.keys(papers) as Paper[]}>{k=><option value={k}>{papers[k]}</option>}</For>
          </select>
          <Show when={!blind()}>
            <button class="peek" disabled={!ids().some(id=>!!get(id).origin)} aria-pressed={pressed(source())}
              onPointerDown={e=>{e.currentTarget.setPointerCapture(e.pointerId);setSource(true)}}
              onPointerUp={sourceOff} onLostPointerCapture={sourceOff} onPointerCancel={sourceOff}
              onKeyDown={e=>{if(e.key===' ')setSource(true)}} onKeyUp={sourceOff} onBlur={sourceOff}>按住看底稿</button>
          </Show>
          <Show when={!!raw()}>
            <button aria-pressed={pressed(align())} onClick={()=>setAlign(!align())}>单独对齐</button>
          </Show>
          <button aria-pressed={pressed(solo())} onClick={()=>setSolo(!solo())}>{solo()?'并排':'单看'}</button>
        </div>
        <Show when={observe()||raw()}><p class="review-tip">{observe()?'在任意成稿上拖框，同步放大。观察区没有编辑权限。':'点图名选择要另存的直出。单独对齐只影响查看。'}</p></Show>
        <div class="review-grid" data-count={solo()?1:ids().length}>
          <For each={solo()?[current()]:ids()}>{card}</For>
        </div>
        <div class="review-nav">
          <button disabled={ids().length<2} onClick={()=>choose(ids()[(ids().indexOf(current())+ids().length-1)%ids().length])}><Icon name="left" size={15}/>上一版</button>
          <small>点图名选中 · 拖动平移</small>
          <button disabled={ids().length<2} onClick={()=>choose(ids()[(ids().indexOf(current())+1)%ids().length])}>下一版<Icon name="right" size={15}/></button>
        </div>
      </div>
      <div class="judgment">
        <h2>{label(current())}</h2>
        <Show when={!raw()} fallback={<DirectPanel/>}>
        <Show when={blind()} fallback={<>
          <Show when={frames(active())?.length}>
            <button class="outline-button" onClick={()=>{setRaw(1);setView(0);setObserve(false)}}>查看直出 · {frames(active())?.length} 张</button>
          </Show>
          <p class="quiet">记录你实际看到的动作和神态。标注仅保存在本机，不改变底稿。</p>
          <label>动作<input maxlength={120} value={entry().pose} placeholder="例如，背手微微探身" onInput={e=>change({pose:e.currentTarget.value})}/></label>
          <label>表情<input maxlength={120} value={entry().expression} placeholder="例如，像在调侃" onInput={e=>change({expression:e.currentTarget.value})}/></label>
          <label>整体观感与适用对白<textarea maxlength={2000} value={entry().impression} placeholder="她在对谁做什么？适合哪句对白？" onInput={e=>change({impression:e.currentTarget.value})}/></label>
          <div class="decisions"><For each={choiceIds}>{d=>
            <button aria-pressed={pressed(entry().decision===d)} onClick={()=>change({decision:d})}>{decisions[d]}</button>
          }</For></div>
          <div class="art-row">
            <button class="primary" disabled={!edits()[current()]||busy()||!p.online} onClick={save}>保存标注</button>
            <Show when={edits()[current()]}><button onClick={()=>discard(current())}>放弃更改</button></Show>
          </div>
          <Show when={notice()}><p class="saved" role="status">{notice()}</p></Show>
          <Show when={error()}><p class="error" role="alert">{error()}</p></Show>
          <Show when={active().origin} keyed>{_origin=> <Evidence/>}</Show>
          <div class="review-actions">
            <button onClick={()=>next(()=>p.open(active(),'talk'))}>讨论这版</button>
            <button onClick={()=>next(()=>p.open(active(),'adopt'))}>前往采用</button>
            <button onClick={()=>next(()=>p.explore(active(),'pose'))}>探索动作</button>
            <button onClick={()=>next(()=>p.explore(active(),'expression'))}>探索表情</button>
          </div>
          <Show when={versions().length>1}>
            <h3>把另一版的表情用在这版动作上</h3>
            <select aria-label="表情来源" value={sample()} onChange={e=>setSample(e.currentTarget.value)}>
              <option value="">选一版作表情参考</option>
              <For each={versions().filter(s=>s.id!==current())}>{s=><option value={s.id}>{title(s)} {p.work.records[s.id]?.expression}</option>}</For>
            </select>
            <button class="outline-button" disabled={!sample()} onClick={()=>next(()=>p.explore(active(),'combination',get(sample())))}>准备组合稿</button>
          </Show>
        </>}>
          <p class="quiet">顺序已打乱，来源和委托暂时隐藏。先记下第一印象，揭晓后保存。</p>
          <label>第一印象<textarea maxlength={2000} value={edits()[current()]?.value.impression??''}
            onInput={e=>change({impression:e.currentTarget.value})} placeholder="她在做什么？你读到了什么情绪？"/></label>
        </Show>
        <button class="outline-button" disabled={busy()||!p.online} onClick={()=>next(()=>p.blindRead(active(),area(),paper()))}>请 Codex 独立读图</button>
        <Show when={view()}><p class="quiet">独立读图使用成稿原画。比较直出或对白请前往讨论。</p></Show>
        </Show>
      </div>
    </div>
  </dialog>
}
