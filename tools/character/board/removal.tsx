import {createSignal, For, onSettled, Show} from 'solid-js'
import {Icon} from './icons.tsx'
import {removalNames, type Thread, type Work, type RemovalPlan, type RemovalTarget} from './protocol.ts'
import './removal.css'

type Snapshot={work:Work;notes:Thread[]}
type Action=RemovalPlan['action']
const actionTitle={delete:'删除',restore:'恢复',purge:'永久清除'}

export function deletions(p:{
  work:()=>Work
  preview:(target:RemovalTarget&{action:Action;revision:string})=>Promise<RemovalPlan>
  commit:(plan:RemovalPlan)=>Promise<Snapshot>
  update:(state:Snapshot)=>void
}){
  const [bin,setBin]=createSignal(false)
  const [plan,setPlan]=createSignal<RemovalPlan|null>(null)
  const [error,setError]=createSignal('')
  const [busy,setBusy]=createSignal(false)
  function close(){
    if(busy())return
    setPlan(null);setError('')
  }
  async function begin(kind:RemovalTarget['kind'],id:string,action:Action='delete'){
    if(busy())return
    setBusy(true)
    try{setPlan(await p.preview({kind,id,action,revision:p.work().revision}))}
    catch(e){setError((e as Error).message)}
    finally{setBusy(false)}
  }
  async function confirm(choice:RemovalPlan){
    if(busy()||plan()!==choice)return
    setBusy(true)
    try{
      const state=await p.commit(choice)
      p.update(state)
      setPlan(null)
    }catch(e){setPlan(null);setError((e as Error).message)}
    finally{setBusy(false)}
  }
  function Prompt(){
    let modal!:HTMLDialogElement
    onSettled(()=>{modal.showModal();return ()=>modal.close()})
    return <dialog ref={modal} class="confirm removal-dialog" aria-label="确认管理操作"
      onCancel={e=>{e.preventDefault();close()}}>
      <Show when={plan()} keyed fallback={<>
        <div class="chatTitle"><h2>无法完成操作</h2></div>
        <div class="materials" role="alert">{error()}</div>
        <footer><div class="actions"><button onClick={close}>知道了</button></div></footer>
      </>}>{q=><>
        <div class="chatTitle"><h2>{actionTitle[q.action]}{removalNames[q.kind]}</h2>
          <button aria-label="关闭确认" disabled={busy()} onClick={close}><Icon name="close"/></button>
        </div>
        <div class="materials">
          <strong>{q.title}</strong>
          <Show when={q.notes.length}>
            <p>涉及 {q.notes.length} 条讨论，包含关联的回复、标注和追问。</p>
            <div class="related-notes">{q.notes.map(n=>'#'+n.number).join('、')}</div>
          </Show>
          <Show when={q.action==='delete'}>
            <p>移入此工作台的回收站，之后可以恢复。永久清除后才释放磁盘空间。</p>
          </Show>
          <Show when={q.action==='restore'}><p>按原编号和引用关系恢复，不会重新派工或自动采用。</p></Show>
          <Show when={q.action==='purge'}>
            <p class="error">清除后无法恢复。只处理此工作台内的文件，不会清理外部素材或模型服务记录。</p>
          </Show>
          <Show when={q.action!=='restore'}>
            <p>{q.kind==='task'?'处理该任务的工作记录、日志和素材副本。已保存的立绘版本仍然保留。':
              q.kind==='sheet'?'包含此版工作副本、预览、母版和评看标注。独立任务的记录与原始素材文件会保留。':
              '包含提问、回复、局部图和对应的本地问答记录。不会删除立绘。'}</p>
          </Show>
        </div>
        <footer><div class="actions">
          <button disabled={busy()} onClick={close}>取消</button>
          <button class={q.action==='restore'?'primary':'danger-action'} disabled={busy()} onClick={()=>confirm(q)}>
            {busy()?'处理中…':q.action==='delete'?'移入回收站':q.action==='restore'?'确认恢复':'确认永久清除'}
          </button>
        </div></footer>
      </>}</Show>
    </dialog>
  }
  function Bin(){
    let modal!:HTMLDialogElement
    const leave=()=>setBin(false)
    onSettled(()=>{modal.showModal();return ()=>modal.close()})
    return <dialog ref={modal} class="confirm bin-dialog" aria-label="回收站" onCancel={leave}>
      <div class="chatTitle"><h2><Icon name="trash"/>回收站<small>{p.work().trash.length}</small></h2>
        <button aria-label="关闭回收站" onClick={leave}><Icon name="close"/></button></div>
      <div class="materials">
        <For each={p.work().trash.slice().reverse()} fallback={<div class="quiet">回收站是空的。</div>}>{r=>
          <section class="recycled">
            <small>{removalNames[r.kind]} · {new Date(r.time).toLocaleString('zh-CN')}</small>
            <strong>{r.title}</strong>
            <Show when={r.notes.length>0}><small>关联讨论 {r.notes.length} 条</small></Show>
            <Show when={r.erasing}><div class="error">清理未完成，请重试。</div></Show>
            <div class="actions">
              <Show when={!r.erasing}><button onClick={()=>begin(r.kind,r.id,'restore')}>恢复</button></Show>
              <button class="danger-text" onClick={()=>begin(r.kind,r.id,'purge')}>{r.erasing?'重试清除':'永久清除'}</button>
            </div>
          </section>
        }</For>
      </div>
    </dialog>
  }
  function Dialog(){
    return <>
      <Show when={bin()}><Bin/></Show>
      <Show when={!!plan()||!!error()}><Prompt/></Show>
    </>
  }
  function BinButton(){
    return <button class="bin-button" aria-label="打开回收站" onClick={()=>setBin(true)}>
      <Icon name="trash" size={15}/>回收站 {p.work().trash.length||''}
    </button>
  }
  return {Dialog,BinButton,begin,busy,openBin:()=>setBin(true),opened:()=>bin()||!!plan()||!!error()}
}
