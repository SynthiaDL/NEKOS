import { createEffect, createMemo, createSignal, For, onSettled, Show } from 'solid-js'
import { render } from '@solidjs/web'
import { Icon, Logo, type Glyph } from './icons.tsx'
import { Confirm, type Dispatch } from './confirm.tsx'
import { atelier } from './atelier.tsx'
import { Review } from './review.tsx'
import { Access, boardFetch, hasPage } from './access.tsx'
import { deletions } from './removal.tsx'
import { Rename } from './rename.tsx'
import { decisions, matchesSheet, sheetName, sheetTitle } from './protocol.ts'
import type { Work, BoardInfo as Info } from './protocol.ts'
import { Stage, clamp, fit, type Tool } from './stage.tsx'
import { modes, papers, type Paper, type Mark, type Question, type Sheet, type Thread } from './protocol.ts'
import './style.css'
import './atelier.css'

const base = (key: string) => key.split('-')[0]
const modeOf = (key: string) => Number(key.split('-')[1] ?? 0)
const tools: [Tool, string][] = [['pin','点选提问'],['rect','框选提问'],['hand','移动画面']]
const views: [Glyph, string][] = [['photo','原画'],['desktop','桌面'],['mobile','手机']]
const localTime = (ms: number) => new Date(ms).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' })

async function request(url: string, init?: RequestInit) {
  const res = await boardFetch(url, init)
  if (!res.ok) throw Error((await res.json().catch(() => null))?.error ?? '工作台连接中断')
  return res.json()
}

function Workbench({ library, resume }: { library: Info; resume:(apply:(next:Info)=>void)=>void }) {
  const [work,setWork] = createSignal<Work>(library)
  const linked=new URLSearchParams(location.hash.slice(1)).get('review')?.split(',')??[]
  const candidates=new Set(library.sheets.filter(s=>!s.reference).map(s=>s.id))
  const initialReview=linked.length&&linked.every(id=>candidates.delete(id))?linked:[]
  const [reviewing,setReviewing]=createSignal(initialReview.length>0)
  const [search,setSearch]=createSignal('')
  const inspect=()=>setReviewing(true)
  function closeReview(){
    setReviewing(false)
    if(initialReview.length){
      initialReview.length=0
      history.replaceState(null,'',location.pathname+location.search)
    }
  }
  // Keep stable identities when inserting, deleting and restoring rows.
  function updateWork(next: Work) {
    const prev=work()
    const existing=new Map(prev.tasks.map(t=>[t.id,t]))
    const tasks=next.tasks.map(task=>{
      const old=existing.get(task.id)
      return old?.id===task.id && old.status===task.status && old.message===task.message && old.result===task.result
        ? old : task
    })
    const changed=next.revision!==prev.revision
    const pastChanged=prev.past.length!==next.past.length||prev.past.some((t,i)=>t.id!==next.past[i].id)
    if (!changed && !pastChanged && next.recordRevision===prev.recordRevision && tasks.length===prev.tasks.length && tasks.every((v,i)=>v===prev.tasks[i])) return
    const byId=new Map(prev.sheets.map(s=>[s.id,s]))
    if(changed){
      const available=new Set(next.sheets.map(s=>s.id))
      if(prev.sheets.some(s=>!available.has(s.id))){
        reconcileReview?.(available)
        setConfirmation(null)
        const fallback=next.sheets.find(s=>s.id===next.adoptions.at(-1)?.sheet)??next.sheets.find(s=>!s.reference)!
        art.reconcile(available,fallback)
        if(pair()&&!available.has(base(pair()!)))setPair(null)
        const d=draft()
        if(d&&!available.has(base(d.mark.image)))setDraft(null)
        else if(d?.beside&&!available.has(base(d.beside)))setDraft({...d,beside:null})
      }
    }
    setWork({...next,tasks,past:pastChanged?next.past:prev.past,
      sheets:changed?next.sheets.map(s=>{
        const old=byId.get(s.id)
        return old&&old.customName===s.customName?old:s
      }):prev.sheets,
      adoptions:changed?next.adoptions:prev.adoptions})
  }
  const sheets = () => work().sheets
  const sheet = (key: string) => sheets().find(s => s.id === base(key))!
  const describe = (key: string) => sheetName(sheet(key)) + (modeOf(key) ? ' · ' + modes[modeOf(key)] : '')
  const key = 'discussion-' + library.id
  function restore(): Question | null {
    try {
      const saved = JSON.parse(sessionStorage.getItem(key) ?? 'null')
      const exists = (image: string) => sheets().some(s => s.views.includes(image))
      if (typeof saved?.text === 'string' && exists(saved.mark.image) && Object.hasOwn(papers, saved.paper)
          && (saved.beside === null || exists(saved.beside))) return saved
    } catch { /* Storage may be disabled. */ }
    return null
  }
  const saved = restore()
  const [image, setImage] = createSignal(saved?.mark.image ?? library.adoptions.at(-1)?.sheet ?? library.sheets[0].id)
  const [pair, setPair] = createSignal<string | null>(saved?.beside ?? null)
  const [tool, setTool] = createSignal<Tool>('pin')
  const [paper, setPaper] = createSignal<Paper>(saved?.paper ?? 'gray')
  const [lens, setLens] = createSignal(fit)
  const [visible, setVisible] = createSignal(true)
  const [notes, setNotes] = createSignal<Thread[]>([])
  const [selected, setSelected] = createSignal('')
  const [draft, setDraft] = createSignal<Omit<Question,'text'> | null>(saved)
  const [body, setBody] = createSignal(saved?.text ?? '')
  createEffect(() => draft() ? JSON.stringify({ ...draft(), text: body() }) : null, value => {
    try {
      if (value) sessionStorage.setItem(key, value)
      else sessionStorage.removeItem(key)
    } catch { /* Sending a question still works without sessionStorage. */ }
  })
  const [online, setOnline] = createSignal(false)
  const [pending, setPending] = createSignal(false)
  const [renaming,setRenaming]=createSignal<Sheet|null>(null)
  const [savingVersion,setSavingVersion]=createSignal(false)
  const [confirmation, setConfirmation] = createSignal<Dispatch | null>(null)
  const [waitingOnly, setWaitingOnly] = createSignal(false)
  const [smallPanel, setSmallPanel] = createSignal<'sheets'|'chat'|null>(null)
  const [copied, setCopied] = createSignal('')
  const [warning, setWarning] = createSignal('')
  const [manual, setManual] = createSignal('')
  const [notice, setNotice] = createSignal('')
  const active = () => sheet(image())
  const view = () => modeOf(image())
  const display = () => Math.ceil(view()/2)
  const long = () => view() > 0 && view()%2 === 0
  const alternate = () => sheets().find(s => s.id !== active().id)!
  const filtered = createMemo(() => notes().filter(n => !waitingOnly() || !n.answer).slice().reverse())
  let composer!: HTMLTextAreaElement, help!: HTMLDialogElement
  let serial = 0, lastResponse = ''
  let reconcileReview: ((available:Set<string>)=>void)|undefined
  resume(next=>{
    if(library.id!==next.id){location.reload();return}
    // Restore notes and sheets together. A paused page may still have notes
    // pointing at versions that were removed during a takeover.
    setOnline(false)
    void refresh()
  })
  async function refresh() {
    if(!hasPage())return
    const token = ++serial
    try {
      const opts = { headers: { 'x-board': library.id } }
      const {notes:list,work:state}: {notes:Thread[];work:Work} = await request('/snapshot',opts)
      if (serial !== token) return
      if(art.busy()||deletion.busy()||savingVersion())return
      updateWork(state)
      const snapshot = JSON.stringify(list)
      if (snapshot !== lastResponse) {
        const answered = list.find(t => t.answer && notes().some(old => old.id === t.id && !old.answer))
        if (answered) {
          setNotice(askedLabel(answered) + ' 收到新回复')
          setWaitingOnly(false)
          setSelected(answered.id)
        }
        syncNotes(list)
        lastResponse = snapshot
      }
      setOnline(true)
    } catch { if (token === serial) setOnline(false) }
  }
  function syncNotes(list:Thread[]){
    const ids=new Set(list.map(t=>t.id))
    if(selected()&&!ids.has(selected()))setSelected('')
    const d=draft()
    if(d?.parent&&!ids.has(d.parent))setDraft(null)
    const q=confirmation()
    if((q?.existing&&!ids.has(q.existing.id))||(q?.question.parent&&!ids.has(q.question.parent)))setConfirmation(null)
    setNotes(list)
  }
  onSettled(() => {
    void refresh()
    const timer = setInterval(refresh, 1800)
    const keys = (event: KeyboardEvent) => {
      if (!hasPage() || help.open || confirmation() || art.modal() || reviewing() || deletion.opened() || renaming() || event.isComposing) return
      if (event.key === 'Escape') {
        if (smallPanel()) setSmallPanel(null)
        else if (talking()) setDraft(null)
        return
      }
      if (event.ctrlKey || event.metaKey || event.altKey || (event.target as Element)?.closest('textarea,select,input')) return
      switch (event.key.toLowerCase()) {
        case 'p': if(talking())setTool('pin'); break
        case 'r': if(talking()||art.local())setTool('rect'); break
        case 'h': setTool('hand'); break
        case '0': setLens(fit); break
        case '=': case '+': zoom(1.25); break
        case '-': zoom(.8); break
      }
    }
    window.addEventListener('keydown', keys)
    return () => { clearInterval(timer); window.removeEventListener('keydown', keys) }
  })

  function change(next: string, beside: string | null) {
    setImage(next)
    setPair(beside === next ? null : beside)
    setLens(fit)
    setSelected('')
    setSmallPanel(null)
    setNotice('')
  }
  function version(item: Sheet) {
    if (!talking()) {
      art.switchSheet(item)
      setSmallPanel(null)
      return
    }
    const key = item.views[view()] ?? item.id
    change(key, pair() && base(pair()!) === item.id ? image() : pair())
  }
  function mode(index: number) {
    const b = pair()
    change(active().views[index], b ? sheet(b).views[index] ?? b : null)
  }
  function zoom(ratio: number) {
    const z = clamp(lens().zoom * ratio, 1, 8)
    setLens(z === 1 ? fit : { ...lens(), zoom: z })
  }
  function mark(pin: Mark) {
    if (pending()) return
    const beside = pin.image === image() ? pair() : image()
    setDraft({ mark: pin, paper: paper(), beside, parent: draft()?.parent })
    setSelected('')
    setWarning('')
    setSmallPanel('chat')
    if (window.innerWidth > 760 && !matchMedia('(pointer:coarse)').matches) composer.focus({ preventScroll: true })
  }
  function locate(q: Question, id: string, pin = q.mark) {
    const key = pin.image
    change(key, key === q.mark.image ? q.beside : base(key) === base(q.mark.image) ? null : q.mark.image)
    setPaper(q.paper)
    setSelected(id)
    setVisible(true)
    if (modeOf(key) === 0) {
      const s = sheet(key)
      const z = clamp(.54 / Math.max(pin.width / s.width, pin.height / s.height), 1, 2.8)
      if (z > 1) setLens({zoom: z, x: (pin.left + pin.width / 2) / s.width, y: (pin.top + pin.height / 2) / s.height})
    }
  }
  const reveal = (id: string) => {
    setSelected(id); setWaitingOnly(false); setSmallPanel('chat')
    requestAnimationFrame(() => document.getElementById('note-'+id)?.scrollIntoView({block: 'nearest'}))
  }
  const askedLabel = (n: Thread) => '提问 ' + n.number
  const disabled = () => !online() || !draft() || !body().trim() || pending()
  const parentOf = (q: Pick<Question,'parent'>) => notes().find(n => n.id === q.parent)
  function follow(n: Thread) {
    locate(n, n.id)
    setDraft({ mark: n.mark, paper: n.paper, beside: n.beside, parent: n.id })
    setSmallPanel('chat')
    setWarning('')
    composer.focus({ preventScroll: true })
  }
  function preview(n?: Thread) {
    if (n) setConfirmation({ question: n, existing: n })
    else if (!disabled()) setConfirmation({ question: { ...draft()!, text: body().trim() } })
  }
  const post = (url: string, data: unknown) => request(url, {
    method: 'POST', headers: { 'content-type':'application/json','x-board':library.id }, body: JSON.stringify(data),
  })
  const canRename=()=>online()&&!pending()&&!art.busy()&&!deletion.busy()
  function beginRename(s:Sheet){
    if(!s.reference&&canRename())setRenaming(s)
  }
  async function saveVersion<T>(action:()=>Promise<T>){
    setSavingVersion(true)
    try {
      const result=await action()
      serial++
      return result
    } finally { setSavingVersion(false) }
  }
  async function saveName(s:Sheet,name:string){
    updateWork(await saveVersion(()=>post('/rename',{id:s.id,previous:sheetName(s),name,revision:work().revision,confirmed:true})))
  }
  async function saveDirect(source:string,index:number,preview:string):Promise<Sheet>{
    const result:{work:Work;id:string}=await saveVersion(()=>post('/save-direct',{
      source,index,preview,revision:work().revision,confirmed:true,
    }))
    updateWork(result.work)
    return result.work.sheets.find(s=>s.id===result.id)!
  }
  const deletion=deletions({
    work,preview:input=>post('/removal-plan',input),
    commit:plan=>post('/remove',{plan,confirmed:true}),
    update:state=>{
      serial++
      updateWork(state.work)
      syncNotes(state.notes)
      lastResponse=JSON.stringify(state.notes)
    },
  })
  const art=atelier({
    board:library.id,active,work,post,online,select:change,original:()=>view()===0,
    inspect,preview:data=>post('/brief',data),
    deleteTask:id=>deletion.begin('task',id),openBin:deletion.openBin,
    setWork:next=>{serial++;updateWork(next)},
    drawer:open=>setSmallPanel(open?'chat':null),
    draw:setTool,
    focus:m=>{
      const s=sheet(m.image)
      change(m.image,pair())
      setLens({zoom:clamp(.76/Math.max(m.width/s.width,m.height/s.height),1,6),
        x:(m.left+m.width/2)/s.width,y:(m.top+m.height/2)/s.height})
    },
  })
  const talking=()=>art.mode()==='talk'
  async function cancel(n: Thread) {
    try { await post('/cancel', { id:n.id, attempt:n.job?.attempt }) }
    catch (e) { setWarning((e as Error).message) }
    await refresh()
  }
  async function send(extra?: string[],goal?:string) {
    const target = confirmation()
    if (pending() || (extra ? !target : disabled())) return
    const existing = target?.existing
    const d = draft()
    setConfirmation(null)
    setPending(true)
    setWarning('')
    setNotice('')
    let id = existing?.id
    try {
      if (!id) {
        id = (await post('/ask', target?.question ?? { ...d, text: body().trim() })).id
        if (d === draft()&&!target?.question.blind) { setDraft(null); setBody('') }
      }
      if (extra) await post('/codex', { id, extra, goal, confirmed: true, previous: existing?.job?.attempt ?? null })
      else setNotice('已记录在本地，未发送给模型。')
    } catch (e) { setWarning((e as Error).message || '保存失败') }
    finally {
      await refresh()
      if (id) reveal(id)
      setPending(false)
    }
  }
  async function copy(n: Thread) {
    const link = '请在 NEKOS 仓库读取这条立绘提问，查看相关图片。仅讨论，不修图。工作台停服后可用同一工具的 reply 命令写回判断和标注。\n' +
      "node tools/character/workbench.ts read '" + library.path.replaceAll("'", "''") + "' " + n.id
    try {
      await navigator.clipboard.writeText(link)
      setNotice('')
      setCopied(n.id)
      setTimeout(() => { if (copied() === n.id) setCopied('') }, 3000)
    } catch { setManual(link); help.showModal() }
  }
  const toolButton = (name: Glyph, label: string, action: () => void, pressed?: () => boolean) =>
    <button title={label} aria-label={label} aria-pressed={pressed ? pressed() ? "true" : "false" : undefined} onClick={action}><Icon name={name}/></button>
  const group = (reference: boolean) => <section>
    <h2><Icon name={reference ? 'photo' : 'layers'}/>{reference ? '参考图' : '试稿版本'}
      <small>{sheets().filter(s => s.reference === reference).length}</small></h2>
    <Show when={!reference}><deletion.BinButton/><input type="search" class="version-search" placeholder="搜索名称、动作、表情" aria-label="搜索试稿"
      value={search()} onInput={e=>setSearch(e.currentTarget.value)}/></Show>
    <For each={sheets().filter(s => s.reference === reference&&(reference||matchesSheet(s,work().records[s.id],search())))} fallback={<p class="quiet">没有匹配的稿件</p>}>{s =>
      <div class="sheet-row"><button class="sheet" aria-pressed={active().id === s.id ? "true" : "false"} onClick={() => version(s)}
        onKeyDown={e=>{if(!reference&&e.key==='F2'){e.preventDefault();beginRename(s)}}}>
        <img src={'/image/'+s.id} alt="" style={{'object-position': s.width > s.height ? 'right center' : 'center 12%'}}/>
        <span><strong title={sheetName(s)} onDblClick={()=>beginRename(s)}>{sheetName(s)}</strong><small>{s.id.toUpperCase()} · {s.width}×{s.height}</small>
          <Show when={s.origin} keyed>{o=><small>来自 {o.source.toUpperCase()}</small>}</Show>
          <Show when={work().records[s.id]} keyed>{r=>
            <small class="record-label" data-decision={r.decision} title={r.impression}>{[decisions[r.decision],r.pose,r.expression].filter(Boolean).join(' · ')}</small>
          }</Show>
          <Show when={art.current()===s.id}><em>当前底稿</em></Show></span>
      </button>
      <Show when={!reference}><div class="sheet-actions">
        <button class="rename-item" aria-label={'重命名立绘 '+s.id.toUpperCase()} title="重命名立绘 · F2"
          disabled={!canRename()} onClick={()=>beginRename(s)}><Icon name="pencil" size={16}/></button>
        <button class="remove-item" aria-label={'删除立绘 '+s.id.toUpperCase()} title="删除立绘版本"
          disabled={!online()||pending()||art.busy()} onClick={()=>deletion.begin('sheet',s.id)}><Icon name="trash" size={16}/></button>
      </div></Show></div>
    }</For>
  </section>

  function Panel(props: { id: string }) {
    return <div class="panel">
      <Show when={pair() || art.display()}>
        <span class="pairlabel">{props.id===image()&&art.display()?
          (art.showBase()?'底稿预览':'组合预览 · 未保存'):describe(props.id)}</span>
      </Show>
      <Stage image={props.id} label={describe(props.id)} paper={paper()} lens={lens()} setLens={setLens}
        replacement={props.id===image() && !view()?art.display():''} areas={art.areas()} protectedAreas={art.retained()}
        tool={tool()} draft={talking()?draft()?.mark??null:null} notes={notes()} selected={selected()}
        mark={m=>{ if(talking())mark(m);else art.mark(m) }} visible={talking() && visible()} open={n => reveal(n.id)}/>
    </div>
  }

  return <main data-drawer={smallPanel() ?? 'none'} data-mode={art.mode()}>
    <header>
      <div class="brand"><Logo/>NEKOS</div><span class="product">立绘工作台</span>
      <Icon name="right" size={14}/><h1>{library.name}</h1>
      <art.Tabs/>
      <art.Status/>
      <span class="status" data-online={String(online())}>{online() ? '本地已连接' : '重新连接中'}</span>
      {toolButton('help', '使用帮助', () => { setManual(''); help.showModal() })}
    </header>
    <button aria-label="关闭面板" class="scrim" onClick={() => setSmallPanel(null)}/>
    <aside class="sheets">
      <div class="drawerTitle">素材库{toolButton('close','关闭素材',() => setSmallPanel(null))}</div>
      {group(false)}
      <Show when={sheets().some(s => s.reference)}>{group(true)}</Show>
    </aside>
    <section class="studio">
      <nav class="bar">
        <div class="narrow library-toggle">{toolButton('layers','素材库',()=>setSmallPanel('sheets'))}</div>
        <div class="tabs">
          <For each={views}>{([name,label],i) =>
            <button aria-label={label} title={label} aria-pressed={display() === i() ? "true" : "false"} disabled={i()>0 && (active().views.length<5 || !!art.local() || !!art.adjusted() || art.showBase())}
              onClick={() => mode(i() === 0 ? 0 : i()*2 - (long() ? 0 : 1))}><Icon name={name}/><span>{label}</span></button>
          }</For>
        </div>
        <Show when={view() !== 0}>
          <button class="line" onClick={() => mode(view() + (long() ? -1 : 1))}>{long() ? '长句' : '短句'}</button>
        </Show>
        <span class="grow"/>
        <button class="compare inspect-button" aria-label="组合评看" title="组合评看与人工标注" onClick={inspect}>
          <Icon name="eye"/><span>评看</span>
        </button>
        <Show when={sheets().length > 1}>
          <button class="compare" title="双图对照" aria-label="双图对照" aria-pressed={!!pair() ? "true" : "false"}
            onClick={() => change(image(), pair() ? null : alternate().views[view()] ?? alternate().id)}>
            <Icon name="pair"/><span>对照</span>
          </button>
        </Show>
        <div class="narrow discussion-toggle">{toolButton('chat','标注讨论',()=>setSmallPanel('chat'))}</div>
      </nav>
      <Show when={pair()}>
        <div class="pair-picker"><span>对照</span><select aria-label="选择对照图" value={base(pair()!)}
          onChange={e => { const s = sheet(e.currentTarget.value); change(image(), s.views[view()] ?? s.id) }}>
          <For each={sheets().map(s=>s.id).filter(id=>id!==active().id)}>{id=><option value={id}>{sheetTitle(sheet(id))}</option>}</For>
        </select></div>
      </Show>
      <div class="stageRow" data-paper={paper()}>
        <Panel id={image()}/>
        <Show when={pair()}>{id => <Panel id={id()}/>}</Show>
        <div class="tools">
          <For each={tools.filter(([k])=>talking()||k==='hand'||(k==='rect'&&art.local()))}>{([k,label]) =>
            toolButton(k,!talking()&&k==='rect'?'框选修改区域':label,()=>setTool(k),()=>k===tool())}</For>
          <Show when={talking()}><i/>{toolButton(visible() ? 'eye' : 'hidden', '显示标注', () => setVisible(!visible()), () => visible())}</Show>
        </div>
      </div>
      <div class="base">
        <div class="papers" aria-label="画布底色">
          <For each={Object.keys(papers) as Paper[]}>{k =>
            <button title={papers[k]} aria-label={papers[k]} class={k} aria-pressed={k === paper() ? "true" : "false"} onClick={()=>setPaper(k)} />
          }</For>
        </div>
        <span class="hint">{tool() === 'pin' ? '点击画面标注' : tool() === 'rect' ? '拖动框选区域' : '拖动画面平移'} · 滚轮缩放</span>
        <div class="zoom">
          {toolButton('minus','缩小',()=>zoom(.8))}
          <button title="恢复适应画面" class="percent" onClick={()=>setLens(fit)}>{Math.round(lens().zoom*100)}%</button>
          {toolButton('plus','放大',()=>zoom(1.25))}
          {toolButton('frame','适应画面',()=>setLens(fit))}
        </div>
      </div>
    </section>
    <aside class="discussion">
      <Show when={talking()} fallback={<art.Side/>}>
      <div class="chatTitle">
        <h2><Icon name="chat"/>标注讨论<small>{filtered().length}</small></h2>
        <div class="narrow discussion-toggle"><art.Status/></div>
        <button class="filter" aria-pressed={waitingOnly() ? "true" : "false"} onClick={()=>setWaitingOnly(!waitingOnly())}>{waitingOnly() ? '查看全部' : '待回复'}</button>
        <div class="narrow discussion-toggle">{toolButton('close','关闭讨论',()=>setSmallPanel(null))}</div>
      </div>
      <Show when={notice()}><div class="notice" role="status">
        <span>{notice()}</span>{toolButton('close','关闭提示',()=>setNotice(''))}
      </div></Show>
      <div class="feed">
        <For each={filtered()} fallback={<div class="empty"><Icon name="pin" size={32}/>
          <b>{waitingOnly() ? '没有待回复的问题' : '从画面上的一处开始'}</b>
          <span>{waitingOnly() ? '切回全部查看之前的讨论。' : '点一下或框选局部，写下你的问题。'}</span>
        </div>}>{n =>
          <article id={'note-'+n.id} data-selected={String(selected() === n.id)}>
            <Show when={parentOf(n)} keyed>{parent =>
              <button class="relation" onClick={()=>reveal(parent.id)}>↳ 追问 #{parent.number}</button>
            }</Show>
            <div class="question-actions"><button class="question" onClick={() => locate(n,n.id)} title="回到提问位置">
              <b class="num">{n.number}</b>
              <span class="where">{describe(n.mark.image)}</span>
              <small>{n.example ? '示例' : localTime(n.time)}</small>
              <span class="message">{n.text}</span>
            </button>
            <button class="remove-item" aria-label={'删除讨论 '+n.number} title="删除这条讨论和后续追问"
              disabled={!online()||pending()||n.job?.state==='running'||n.job?.state==='cancelling'}
              onClick={()=>deletion.begin('note',n.id)}><Icon name="trash" size={16}/></button></div>
            <Show when={n.answer} keyed>{a => <div class="answer">
              <div class="answerMeta">
                <b><Icon name="sparkle" size={17}/>{a.source === 'codex' ? 'Codex' : 'Agent'}</b>
                <button class="follow" disabled={pending()} onClick={()=>follow(n)}>继续追问</button>
              </div>
              <p>{a.text}</p>
              <For each={a.marks}>{(m,i) =>
                <button class="link" onClick={()=>locate(n,n.id,m)}><Icon name="target" size={14}/>{describe(m.image)}{a.marks.filter(v=>v.image===m.image).length>1?' · '+(i()+1):''}</button>
              }</For>
              <Show when={!sheet(n.mark.image).reference}>
                <div class="carry">
                  <button class="try-note" onClick={()=>art.useNote(n,'trial')}><Icon name="brush" size={14}/>用这条建议试画</button>
                  <button class="try-note" onClick={()=>art.useNote(n,'generate')}><Icon name="sparkle" size={14}/>转到生成</button>
                </div>
              </Show>
            </div>}</Show>
            <Show when={!n.answer}>
              <Show when={n.job} keyed>{job => <div class="job" data-state={job.state} role="status">
                <span>{job.message}</span>
                <Show when={job.state === 'running'}>
                  <button onClick={()=>cancel(n)}>取消</button>
                </Show>
              </div>}</Show>
              <Show when={n.job?.state !== 'running' && n.job?.state !== 'cancelling'}>
                <div class="noteActions">
                  <button class="ask" disabled={!online() || pending()} onClick={()=>preview(n)}>
                    <Icon name="sparkle" size={15}/>{n.job ? '重新询问' : '询问 Codex'}
                  </button>
                  <button class="copy" onClick={()=>copy(n)}>
                    <Icon name={copied() === n.id ? 'check' : 'copy'} size={15}/>
                    {copied() === n.id ? '已复制，粘贴到聊天' : '复制给 Agent'}
                  </button>
                </div>
              </Show>
            </Show>
          </article>
        }</For>
      </div>
      <div class="compose">
        <Show when={draft()} keyed>{d => <div class="selection">
          <button onClick={()=>locate({...d, text:''},'')}><Icon name="pin" size={15}/>
            <Show when={parentOf(d)} keyed>{p => '追问 #' + p.number + ' · '}</Show>{describe(d.mark.image)}
            <span>{d.mark.width*d.mark.height === 1 ? '点选' : '框选'}</span></button>
          {toolButton('close','清除选区',()=>setDraft(null))}
        </div>}</Show>
        <textarea ref={composer} aria-label="提问内容" maxlength={4000} value={body()} readonly={pending()}
          placeholder={draft()?.parent ? '继续讨论，也可以重新选位置…' : draft() ? '想让 Agent 看看这里的什么细节？' : '在画面上选个位置，再写下问题…'}
          onInput={e=>setBody(e.currentTarget.value)}
          onKeyDown={e=>{ if (!e.isComposing && (e.ctrlKey || e.metaKey) && e.key === 'Enter') void send() }}/>
        <div class="send">
          <button title="只保存在本地 · Ctrl + Enter" disabled={disabled()} onClick={()=>send()}>仅记录</button>
          <button class="primary" disabled={disabled()} onClick={()=>preview()}>
            <Icon name="sparkle" size={17}/>{pending() ? '提交中' : '询问 Codex'}</button>
        </div>
        <Show when={warning()}><span class="error" role="alert">{warning()}</span></Show>
      </div>
      </Show>
    </aside>
    <art.Dialog/>
    <deletion.Dialog/>
    <Show when={renaming()} keyed>{s=>
      <Rename sheet={s} current={sheets().find(v=>v.id===s.id)} online={online()} saving={savingVersion()}
        save={name=>saveName(s,name)} close={()=>setRenaming(null)}/>
    }</Show>
    <Show when={reviewing()}>
      <Review board={library.id} work={work()} active={active().id} pair={pair()&&base(pair()!)} initial={initialReview}
        paper={paper()} online={online()&&!pending()} close={closeReview} saveDirect={saveDirect}
        reconcile={apply=>{reconcileReview=apply}}
        save={async record=>{
          const next:Work=await post('/record',record)
          serial++
          updateWork(next)
          return next.records[record.sheet].id
        }}
        open={(sheet,next)=>{change(sheet.id,null);art.enter(next,sheet)}}
        explore={art.explore}
        blindRead={(sheet,area,background)=>{
          change(sheet.id,null)
          art.enter('talk',sheet)
          const original=area?sheets().find(s=>s.id===area.image):null
          const pin=area&&original?.width===sheet.width&&original.height===sheet.height?{...area,image:sheet.id}:
            {image:sheet.id,left:0,top:0,width:sheet.width,height:sheet.height}
          setConfirmation({question:{text:'独立读图 · 第一印象',mark:pin,paper:background,beside:null,blind:true}})
        }}/>
    </Show>
    <Show when={confirmation()} keyed>{target =>
      <Confirm request={target} sheets={sheets()} notes={notes()} describe={describe} send={send} close={()=>setConfirmation(null)}/>
    }</Show>
    <dialog ref={help}>
      <div class="chatTitle"><h2>立绘工作台</h2>{toolButton('close','关闭帮助',()=>help.close())}</div>
      <p>点选或框选细节。「仅记录」保存在本地。「询问 Codex」可选附图，确认后只读讨论。点回复下的标记定位，或继续追问。</p>
      <p>试画用 GIMP 分层，生成可用 ImageGen。确认修改范围后另存版本。采用只更换下次打开的底稿，不授予发布许可。</p>
      <p>可继续提交其他试画或生成。点开「任务」可分别取消或查看结果。</p>
      <p>点试稿旁的铅笔或双击名称即可改名。选中版本按钮时也可以按 F2。图号和讨论保持不变。</p>
      <p>在「评看」中并排或匿名查看动作和表情，按住空格回看每版的底稿。用「观察区」同步放大。保留、淘汰和实际观感都只作本地标注。</p>
      <p>在「评看」点「查看直出」，可另存 GIMP 合成前的原图，或用副本试画、生成。请在副本上重新指定修改范围。</p>
      <Show when={manual()}><textarea aria-label="手动复制引用" readonly value={manual()} onFocus={e=>e.currentTarget.select()}/></Show>
      <p class="keys">P 点选　R 框选　H 移动　0 适应画面<br/>滚轮缩放 · Shift 拖动平移 · Ctrl + Enter 仅记录</p>
    </dialog>
  </main>
}

function BoardApp(){
  const [library,setLibrary]=createSignal<Info>()
  let resume:((next:Info)=>void)|undefined
  function ready(next:Info){
    document.title=next.name+' · NEKOS'
    if(resume)resume(next)
    else setLibrary(next)
  }
  return <>
    <Show when={library()} keyed>{info=><Workbench library={info} resume={apply=>{resume=apply}}/>}</Show>
    <Access ready={ready}/>
  </>
}
render(BoardApp,document.getElementById('app')!)
