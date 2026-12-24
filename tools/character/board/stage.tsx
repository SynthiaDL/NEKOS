import { createSignal, For, onSettled, Show } from 'solid-js'
import { Icon } from './icons.tsx'
import type { Mark, Paper, Thread } from './protocol.ts'

export type Tool = 'pin' | 'rect' | 'hand'
export type Lens = { zoom: number; x: number; y: number }
export const fit: Lens = { zoom: 1, x: 0.5, y: 0.5 }
export const clamp = (x: number, min: number, max: number) => Math.max(min, Math.min(x, max))
export const point = (m: Mark) => m.width === 1 && m.height === 1

type Props = {
  replacement?: string
  areas: Mark[]
  protectedAreas?: Mark[]
  image: string
  label: string
  paper: Paper
  lens: Lens
  setLens: (lens: Lens) => void
  tool: Tool
  draft: Mark | null
  notes: Thread[]
  selected: string
  mark: (mark: Mark) => void
  open: (t: Thread) => void
  visible: boolean
}

export function Stage(p: Props) {
  const [area, setArea] = createSignal({ w: 1, h: 1 })
  const [size, setSize] = createSignal({ w: 1, h: 1, image: '' })
  const key=()=>p.replacement||'/image/'+p.image
  const [error, setError] = createSignal('')
  const [drag, setDrag] = createSignal<Mark | null>(null)
  let box!: HTMLDivElement, raster!: HTMLImageElement
  const scale = () => Math.max(0.001, Math.min((area().w - 22) / size().w, (area().h - 24) / size().h)) * p.lens.zoom
  const width = () => size().w * scale(), height = () => size().h * scale()
  const shift = (available: number, extent: number, pos: number) =>
    extent < available ? (available - extent) / 2 : clamp(available / 2 - extent * pos, available - extent, 0)
  const left = () => shift(area().w, width(), p.lens.x), top = () => shift(area().h, height(), p.lens.y)
  const ready = () => size().image === key() && raster?.complete
  const coords = (e: MouseEvent) => {
    const r = box.getBoundingClientRect()
    return { x: e.clientX - r.left, y: e.clientY - r.top }
  }
  const pixel = (e: MouseEvent) => {
    const { x, y } = coords(e)
    return { x: Math.floor((x - left()) / scale()), y: Math.floor((y - top()) / scale()) }
  }
  onSettled(() => {
    const resize = new ResizeObserver(([e]) => setArea({ w: e.contentRect.width, h: e.contentRect.height }))
    resize.observe(box)
    const wheel = (e: WheelEvent) => {
      if (!ready() || e.ctrlKey) return
      e.preventDefault()
      const {x, y} = coords(e)
      const zoom = clamp(p.lens.zoom * Math.exp(-e.deltaY * .0017), 1, 8)
      const ratio = p.lens.zoom / zoom
      p.setLens(zoom === 1 ? fit : { zoom,
        x: (x - left() + (area().w / 2 - x) * ratio) / width(),
        y: (y - top() + (area().h / 2 - y) * ratio) / height() })
    }
    box.addEventListener('wheel', wheel, { passive: false })
    return () => { resize.disconnect(); box.removeEventListener('wheel', wheel) }
  })

  let start: { pointer: number; x: number; y: number; cx: number; cy: number; lens: Lens; tool: Tool; key: string } | null
  function down(e: PointerEvent) {
    if (!ready() || !e.isPrimary || e.button !== 0 || (e.target as Element).closest('button')) return
    const {x, y} = pixel(e)
    const tool = e.shiftKey ? 'hand' : p.tool
    if (tool !== 'hand' && (x < 0 || y < 0 || x >= size().w || y >= size().h)) return
    start = { pointer: e.pointerId, x, y, cx: e.clientX, cy: e.clientY, tool, key: key(), lens: p.lens }
    box.setPointerCapture(e.pointerId)
  }
  function update(e: PointerEvent, commit: boolean) {
    if (!start || e.pointerId !== start.pointer) return
    if (start.key !== key() || !ready()) return cancel()
    const s = start
    if (s.tool === 'hand') {
      p.setLens({ zoom: s.lens.zoom, x: clamp(s.lens.x + (s.cx - e.clientX) / width(), 0, 1),
        y: clamp(s.lens.y + (s.cy - e.clientY) / height(), 0, 1) })
    } else {
      const pos = pixel(e)
      const x = s.tool === 'pin' ? s.x : clamp(pos.x, 0, size().w - 1)
      const y = s.tool === 'pin' ? s.y : clamp(pos.y, 0, size().h - 1)
      const m = { image: p.image, left: Math.min(x, s.x), top: Math.min(y, s.y),
        width: Math.abs(x - s.x) + 1, height: Math.abs(y - s.y) + 1 }
      if (commit) p.mark(m)
      else setDrag(m)
    }
    if (commit) cancel()
  }
  function cancel() { start = null; setDrag(null) }
  const pins = () => [
    ...p.notes.flatMap(thread => [
      { mark: thread.mark, thread, agent: false },
      ...(p.selected===thread.id ? thread.answer?.marks ?? [] : []).map(mark => ({mark, thread, agent: true})),
    ]).filter(v => p.visible && v.mark.image === p.image),
    ...[drag() ?? p.draft].flatMap(mark => mark?.image === p.image ? [{ mark, thread: null, agent: false }] : []),
  ]
  return <div class="stage" ref={box} data-tool={p.tool} aria-label={p.label} role="group"
    onPointerDown={down} onPointerMove={e => update(e, false)} onPointerUp={e => update(e, true)}
    onPointerCancel={cancel} onLostPointerCapture={cancel}>
    <div class={'raster ' + p.paper} style={{ left: left()+'px', top: top()+'px', width: width()+'px', height: height()+'px',
      visibility: size().image === key() ? 'visible' : 'hidden' }}>
      <img ref={raster} draggable={false} alt={p.label} src={key()}
        onLoad={() => { setError(''); setSize({ w: raster.naturalWidth, h: raster.naturalHeight, image: key() }) }}
        onError={() => setError('无法读取画面，请检查本地服务')}/>
      <For each={p.areas.filter(m=>m.image===p.image)}>{(r,i)=>
        <span class="edit-area" style={{left:r.left*scale()+'px',top:r.top*scale()+'px',
          width:r.width*scale()+'px',height:r.height*scale()+'px'}}><b>{i()+1}</b></span>
      }</For>
      <For each={p.protectedAreas?.filter(m=>m.image===p.image)}>{(r,i)=>
        <span class="edit-area reserved" style={{left:r.left*scale()+'px',top:r.top*scale()+'px',
          width:r.width*scale()+'px',height:r.height*scale()+'px'}}><b>保 {i()+1}</b></span>
      }</For>
      <For each={pins()}>{({mark: m, thread, agent}) => {
        const label = thread ? (agent ? 'Agent 回标 ' : '提问 ') + thread.number : '待提问'
        const offset = point(m) ? .5 : 0
        const x = () => (m.left + offset) * scale(), y = () => (m.top + offset) * scale()
        const dx = () => (agent ? x() + left() >= 38 : x() + left() > area().w - 38) ? -21 : 21
        const dy = () => y() + top() < 38 ? 20 : -20
        return <div class={'anchor' + (agent ? ' response' : '') + (!thread ? ' draft' : '')}
          data-active={String(!thread || p.selected === thread.id)}
          style={{ left: x()+'px', top: y()+'px' }}>
          <Show when={!point(m)}><span class="outline" style={{ width: m.width * scale() + 'px', height: m.height * scale() + 'px' }}/></Show>
          <span class="leader" style={{ transform:'rotate(' + Math.atan2(dy(), dx()) + 'rad)' }}/>
          <button title={label} aria-label={label} disabled={!thread} class="pin"
            style={{ left: dx() + 'px', top: dy() + 'px', transform: 'translate(-50%, -50%)' }}
            onClick={() => { if (thread) p.open(thread) }}>
            {thread ? (agent ? <Icon name="sparkle" size={15}/> : thread.number) : <Icon name="plus" size={16}/>}
          </button>
        </div>
      }}</For>
    </div>
    <Show when={error()}><div class="error">{error()}</div></Show>
  </div>
}
