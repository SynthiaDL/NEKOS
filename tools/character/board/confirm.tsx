import { createSignal, For, onSettled, Show } from 'solid-js'
import { ancestry, detailBounds, directViews, materials, showDetail, type Question, type Sheet, type Thread } from './protocol.ts'
import { Icon } from './icons.tsx'

export type Dispatch = { question: Question; existing?: Thread }

export function Confirm(props: {
  request: Dispatch
  sheets: Sheet[]
  notes: Thread[]
  describe: (key: string) => string
  send: (keys: string[],goal?:string) => void
  close: () => void
}) {
  let modal!: HTMLDialogElement
  const question = props.request.question
  const { required, optional } = materials(props.sheets, question)
  const detail=showDetail(props.sheets,question)
  const direct=directViews(props.sheets,question)
  const history = ancestry(props.notes, question.parent)
  const goal=question.blind?undefined:props.sheets.find(s=>s.views.includes(question.mark.image))?.origin?.goal
  const [includeGoal,setIncludeGoal]=createSignal(false)
  let crop!: HTMLCanvasElement
  const background = question.paper === 'black' ? 'black' : 'white'
  function preview(image: HTMLImageElement) {
    const area = detailBounds(question.mark, { width: image.naturalWidth, height: image.naturalHeight })
    const scale = 180 / Math.max(area.width, area.height)
    crop.width = Math.max(1, Math.round(area.width * scale))
    crop.height = Math.max(1, Math.round(area.height * scale))
    const ctx = crop.getContext('2d')!
    ctx.fillStyle = background
    ctx.fillRect(0,0,crop.width,crop.height)
    ctx.drawImage(image,area.left,area.top,area.width,area.height,0,0,crop.width,crop.height)
  }
  const references = optional.filter(k => props.sheets.some(s => s.id === k && s.reference))
  const previous = optional.filter(k => props.sheets.some(s=>!s.reference&&s.id===k))
  const screens = optional.filter(k => !references.includes(k)&&!previous.includes(k))
  const [extra, setExtra] = createSignal(references)
  function toggle(key: string) {
    setExtra(prev => prev.includes(key) ? prev.filter(x => x !== key) : [...prev,key])
  }
  const options = (label: string, keys: string[]) => <Show when={keys.length}>
    <h3>{label}</h3>
    <div class="choices"><For each={keys}>{k =>
      <label><input type="checkbox" checked={extra().includes(k)} onChange={()=>toggle(k)}/>
        <img src={'/image/'+k} alt=""/><span>{props.describe(k)}</span>
      </label>
    }</For></div>
  </Show>
  onSettled(() => { modal.showModal(); return () => modal.close() })
  return <dialog class="confirm" ref={modal} onCancel={props.close} aria-labelledby="sendTitle">
    <div class="chatTitle">
      <h2 id="sendTitle"><Icon name="sparkle"/>询问 Codex</h2>
      <button aria-label="关闭发送预览" onClick={props.close}><Icon name="close"/></button>
    </div>
    <div class="materials">
      <div class="excerpt">{question.text}</div>
      <Show when={question.blind}>
        <p>请 Codex 描述画面里的动作和神情。只发下方画面，不发送稿名、生成要求、人工观感或以前的讨论。</p>
      </Show>
      <Show when={goal}><div class="attach-goal">
        <label><input type="checkbox" checked={includeGoal()} onChange={e=>setIncludeGoal(e.currentTarget.checked)}/> 按本版目标比较</label>
        <Show when={includeGoal()}><div class="excerpt">{goal}</div></Show>
      </div></Show>
      <Show when={history.length}>
        <details>
          <summary>附带这条追问的 {history.length} 轮对话和标注</summary>
          <For each={history}>{n => <section><b>#{n.number}　{n.text}</b><p>{n.answer?.text}</p></section>}</For>
        </details>
      </Show>
      <h3>提问位置和相关画面</h3>
      <div class="required">
        <Show when={detail}><div><canvas ref={crop} aria-label="本次发送的局部图"/><span>标注局部</span></div></Show>
        <For each={required}>{k =>
          <div><img src={'/image/'+k} alt="" style={{background}}
            onLoad={e=>{if (detail&&k === question.mark.image) preview(e.currentTarget)}}/>
            <span>{props.describe(k)}</span></div>
        }</For>
      </div>
      {options('参考图', references)}
      <Show when={direct.length}>
        <h3>另附直出 · 仅作对照</h3>
        <div class="choices"><For each={direct}>{r=>
          <label><input type="checkbox" checked={extra().includes(r.key)} onChange={()=>toggle(r.key)}/>
            <img src={'/'+r.key} alt=""/><span>{r.sheet.toUpperCase()} 直出 {r.index}</span></label>
        }</For></div>
      </Show>
      {options('另附实机截图', screens)}
      <Show when={previous.length}>
        <details><summary>另附其他版本 · {extra().filter(k=>previous.includes(k)).length} 张</summary>
          {options('选择要比较的原画',previous)}</details>
      </Show>
    </div>
    <footer>
      <small>确认有权将以上内容发送给 Codex。本次使用独立只读会话，消耗模型额度。</small>
      <div class="actions">
        <button onClick={props.close}>返回</button>
        <button class="primary" onClick={()=>props.send(extra(),includeGoal()?goal:undefined)}><Icon name="send" size={16}/>发送并询问 · {required.length + extra().length + Number(detail)} 张图</button>
      </div>
    </footer>
  </dialog>
}
