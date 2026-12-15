import { createSignal, For, onCleanup, Show } from 'solid-js'
import { createStore } from 'solid-js/store'
import type { HistoryPage } from './boundary.ts'
import type { Change, createClient } from './client.ts'
import type { Speed } from './adv/playback.ts'

type Module = typeof import('./adv/replay.ts')
type Client = ReturnType<typeof createClient>

export function createReader(client: Client, focusDraft: () => void, openSaves: () => void) {
  const [history, setHistory] = createStore<HistoryPage>({before: 0, opening: null, openingBackground: null, turns: []})
  const [active, setActive] = createSignal(false)
  const [ready, setReady] = createSignal(false)
  const [writing, setWriting] = createSignal(false)
  let story!: HTMLElement, root!: HTMLDivElement
  let prefer = localStorage.getItem('reader-mode') === 'adv'
  let reader: Module | undefined
  let adv: ReturnType<Module['mountReplay']> = null
  let cursor: string | undefined, scroll: number | 'end' | undefined
  let speed: Speed = 'normal', suspended = false, disposed = false

  function compose() {
    if (client.locked()) return
    if (adv) {
      setWriting(true)
      adv.suspend(true)
    }
    focusDraft()
  }
  function resume() {
    if (!writing()) return
    setWriting(false)
    adv?.suspend(suspended)
    if (!suspended) root.focus({preventScroll: true})
  }
  function stop() {
    setWriting(false)
    if (adv) {
      speed = adv.speed()
      adv.destroy()
      adv = null
    }
    setReady(false)
  }
  function show(id?: string, previous = false, turn?: number) {
    stop()
    const session = client.session()
    const enabled = !!(prefer && reader && session)
    if (enabled && !active()) scroll = story.scrollTop
    document.body.classList.toggle('reading-adv', enabled)
    setActive(enabled)
    if (!enabled || !reader || !session) {
      if (scroll != null) story.scrollTop = scroll === 'end' ? story.scrollHeight : scroll
      scroll = undefined
      return
    }
    try {
      adv = reader.mountReplay(root, history, session.scene || '自由故事', {id, previous, turn}, {
        speed, onEnd: compose,
        interaction: {locked: client.locked, historyActions: Navigation},
        onEarlier: client.before() ? () => void client.earlier('previous') : undefined
      })
      setReady(!!adv)
      adv?.suspend(suspended)
      if (adv && !suspended && document.activeElement?.id !== 'draft') root.focus({preventScroll: true})
    } catch {
      client.warn('ADV 阅读加载失败，已切回文字阅读。')
      prefer = false
      show()
    }
  }
  async function enable() {
    try { reader ??= await import('./adv/replay.ts') }
    catch { prefer = false; client.warn('无法加载 ADV 阅读器。'); return }
    if (prefer && !disposed) show(cursor)
  }
  function toggle() {
    cursor = adv?.current() ?? cursor
    prefer = !prefer
    localStorage.setItem('reader-mode', prefer ? 'adv' : 'text')
    if (prefer) void enable()
    else show()
  }
  function publish(data: HistoryPage | null, change: Change) {
    const height = story.scrollHeight
    const follow = height - story.clientHeight - story.scrollTop < 100
    if (change === 'reset' || !data) {
      cursor = undefined
      setHistory(data ?? {before: 0, opening: null, openingBackground: null, turns: []})
      if (active()) scroll = 'end'
      else story.scrollTop = data ? story.scrollHeight : 0
      show()
    } else if (change === 'append') {
      resume()
      const row = data.turns.at(-1)!
      setHistory('turns', history.turns.length, row)
      if (follow) {
        if (active()) scroll = 'end'
        else story.scrollTop = story.scrollHeight
      }
      if (reader && adv) {
        try { adv.append(reader.replayPages({turns: [row]})) }
        catch { show() }
      } else if (prefer) show()
    } else {
      const start = adv?.current()
      setHistory({...data, turns: [...data.turns, ...history.turns]})
      if (active()) {
        scroll = 'end'
        show(start, change === 'previous', change === 'older' ? data.turns.at(-1)?.turn : undefined)
      } else story.scrollTop += story.scrollHeight - height
    }
  }
  if (prefer) void enable()
  onCleanup(() => {
    disposed = true
    stop()
    document.body.classList.remove('reading-adv')
  })

  function Mode() {
    return <button id="mode" onClick={toggle} disabled={!client.session()} aria-pressed={active()}
      aria-label={active() ? '切换到文字阅读' : '切换到 ADV 阅读'}>{active() ? '文字' : 'ADV'}</button>
  }
  function Navigation(props: {close: () => void}) {
    return <nav id="adv-nav">
      <button id="adv-earlier" disabled={!client.canLoad()} onClick={() => { props.close(); void client.earlier('older') }}>更早回合</button>
      <button id="adv-latest" onClick={() => { props.close(); adv?.latest() }}>最新回合</button>
    </nav>
  }
  function Readers() {
    return <>
      <main id="story" ref={story} hidden={active()} onScroll={() => {
        if (!active() && story.scrollTop <= 80) void client.earlier()
      }}>
        <article id="pages">
          <Show when={!client.session()}>
            <div class="intro"><img src="/192.png" alt=""/><h3>NEKOS</h3>
              <p role="status">{client.state() ? '从一段新的故事开始，或接着上次阅读。' : client.notice() || '正在连接…'}</p>
              <Show when={client.state()}><button class="primary" onClick={openSaves}>选择场景或存档</button></Show>
            </div>
          </Show>
          <Show when={history.opening}><p>{history.opening}</p></Show>
          <For each={history.turns}>{row => <>
            <Show when={row.input}><p class="input">{row.input}</p></Show>
            <time>第 {row.turn} 回合 · {row.time}</time><p>{row.body}</p>
          </>}</For>
        </article>
      </main>
      <div id="adv" ref={root} hidden={!ready()} inert={writing()} classList={{"adv-writing": writing()}}/>
      <div id="adv-empty" hidden={!active() || ready()}>还没有正文。输入第一句台词，或点击「继续」。</div>
    </>
  }
  return { Mode, Readers, publish, compose, resume, active, ready, writing,
    suspend(value: boolean) { suspended = value; adv?.suspend(value || writing()) } }
}
