import { createSignal, onSettled, Show } from 'solid-js'
import { Logo } from './icons.tsx'
import type { BoardInfo, PageEntry } from './protocol.ts'

type Pause = { challenge?:string; message?:string }

// A document gets a fresh capability. A duplicated tab can inherit storage,
// but cannot inherit this value. Never put it in a URL or a shared cookie.
let token: string | undefined
const [pause,setPause]=createSignal<Pause>()
export const hasPage = () => !!token

export async function boardFetch(url:string, init:RequestInit={}) {
  const page=token
  if(!page) throw Error('当前页面已暂停。')
  const headers=new Headers(init.headers)
  headers.set('X-Page',page)
  const response=await fetch(url,{...init,headers})
  if(page!==token)throw Error('页面已切换，请重新核对。')
  if(response.headers.has('X-Page-Inactive')){
    token=undefined
    setPause({challenge:response.headers.get('X-Replace')??undefined})
    throw Error('当前页面已暂停。')
  }
  return response
}

export function Access(p:{ready:(library:BoardInfo)=>void}) {
  const [pending,setPending]=createSignal(false)
  const [entered,setEntered]=createSignal(false)
  let generation=0
  async function enter(replace?:string) {
    if(pending()||token)return
    const epoch=++generation
    setPending(true)
    try{
      const headers:Record<string,string>={'X-Workbench':'page'}
      if(replace)headers['X-Replace']=replace
      const res=await fetch('/enter',{method:'POST',headers})
      if(!res.ok)throw Error()
      const result:PageEntry=await res.json()
      if(epoch!==generation){
        if('token' in result)leave(result.token)
        return
      }
      if('challenge' in result){
        setPause({challenge:result.challenge,message:replace?'使用中的页面已变化，请重新确认。':undefined})
        return
      }
      token=result.token
      setEntered(true)
      setPause(undefined)
      p.ready(result.library)
    }catch{
      if(epoch===generation)setPause({message:'暂时无法连接，请检查本地服务后重试。'})
    }finally{if(epoch===generation)setPending(false)}
  }
  function leave(page:string) {
    void fetch('/leave',{method:'POST',keepalive:true,
      headers:{'X-Workbench':'page','X-Page':page}}).catch(()=>{})
  }
  onSettled(()=>{
    const hide=()=>{
      generation++
      setPending(false)
      if(token)leave(token)
      token=undefined
    }
    const show=(event:PageTransitionEvent)=>{if(event.persisted)void enter()}
    window.addEventListener('pagehide',hide)
    window.addEventListener('pageshow',show)
    void enter()
    return ()=>{
      window.removeEventListener('pagehide',hide)
      window.removeEventListener('pageshow',show)
      hide()
    }
  })
  function Prompt(){
    let dialog!:HTMLDialogElement
    onSettled(()=>{dialog.showModal();return ()=>dialog.close()})
    return <dialog ref={dialog} class="page-access" aria-labelledby="page-title" onCancel={e=>e.preventDefault()}>
      <div class="brand"><Logo/>NEKOS · 立绘工作台</div>
      <h2 id="page-title">{entered()?'此页面已暂停':pause()?.challenge?'工作台已在其他页面打开':'工作台未连接'}</h2>
      <Show when={pause()?.challenge}>
        <p>一次只能在一个页面操作。接管后，原页面会暂停，未保存的内容留在原页面。正在制作的任务会继续。</p>
      </Show>
      <Show when={pause()?.message}><p role="status">{pause()?.message}</p></Show>
      <footer>
        <button disabled={pending()} onClick={()=>void enter()}>重新连接</button>
        <Show when={pause()?.challenge}>
          <button class="primary" disabled={pending()} onClick={()=>void enter(pause()?.challenge)}>接管工作台</button>
        </Show>
      </footer>
    </dialog>
  }
  return <Show when={!!pause()}><Prompt/></Show>
}
