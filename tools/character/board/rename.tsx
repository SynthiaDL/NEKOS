import { createMemo, createSignal, onSettled, Show } from 'solid-js'
import { Icon } from './icons.tsx'
import { downloadName, renamedSheet, sheetName, type Sheet } from './protocol.ts'

export function Rename(p:{
  sheet:Sheet; current?:Sheet; online:boolean; saving:boolean
  save:(name:string)=>Promise<void>; close:()=>void
}){
  let dialog!:HTMLDialogElement,input!:HTMLInputElement
  const original=sheetName(p.sheet)
  const [value,setValue]=createSignal(original)
  const [error,setError]=createSignal('')
  const candidate=createMemo(()=>{
    try { return {sheet:renamedSheet(p.sheet,value())} }
    catch(e) { return {error:(e as Error).message} }
  })
  const problem=()=>!p.current?'这个版本已移到回收站':
    sheetName(p.current)!==original?'名称已在其他页面更改，请关闭后重新打开。':
    !p.online?'等待工作台重新连接…':candidate().error
  const disabled=()=>p.saving||!!problem()||candidate().sheet?.customName===p.sheet.customName
  function edit(next:string){
    setError('')
    setValue(next)
  }
  async function save(){
    if(disabled())return
    setError('')
    try { await p.save(sheetName(candidate().sheet!));p.close() }
    catch(e){setError((e as Error).message)}
  }
  onSettled(()=>{
    dialog.showModal()
    input.select()
    return ()=>dialog.close()
  })
  return <dialog ref={dialog} class="confirm rename" aria-labelledby="rename-title"
    onCancel={e=>{e.preventDefault();if(!p.saving)p.close()}}>
    <div class="chatTitle">
      <h2 id="rename-title"><Icon name="pencil"/>重命名立绘<small>{p.sheet.id.toUpperCase()}</small></h2>
      <button aria-label="关闭重命名" disabled={p.saving} onClick={p.close}><Icon name="close"/></button>
    </div>
    <div class="materials">
      <img src={'/image/'+p.sheet.id} alt=""/>
      <div>
        <label for="version-name">版本名称</label>
        <input id="version-name" ref={input} type="text" autocomplete="off" autofocus
          value={value()} readonly={p.saving} aria-describedby="name-hint" onInput={e=>edit(e.currentTarget.value)}
          onKeyDown={e=>{if(!e.isComposing&&e.key==='Enter'){e.preventDefault();void save()}}}/>
        <small id="name-hint"><Show when={problem()||error()} fallback={
          candidate().sheet&&'下载为 '+downloadName(candidate().sheet!,'png')
        }>{message=><span class="error" role="alert">{message()}</span>}</Show></small>
      </div>
    </div>
    <footer>
      <Show when={p.sheet.customName}>
        <button disabled={p.saving} onClick={()=>edit(p.sheet.name)}>恢复原名</button>
      </Show>
      <span class="grow"/>
      <button disabled={p.saving} onClick={p.close}>取消</button>
      <button class="primary" disabled={disabled()} onClick={save}>{p.saving?'保存中…':'保存名称'}</button>
    </footer>
  </dialog>
}
