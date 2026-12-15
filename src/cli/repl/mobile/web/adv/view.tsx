import { createSignal, For, onCleanup, Show, type Component } from 'solid-js'
import { createDialog } from '../dialog.tsx'
import { render } from 'solid-js/web'
import { createPlayback, type Playback, type Position, type Speed } from './playback.ts'
import { readStory, type Page } from './story.ts'

function Icon(props: { path: string }) {
  return <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true" fill="none"
    stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
    <path d={props.path}/>
  </svg>
}

export type Options = {
  initialIndex?: number
  speed?: Speed
  onEnd?: () => void
  onEarlier?: () => void
  interaction?: {
    locked: () => boolean
    historyActions: Component<{close: () => void}>
  }
}

export function mountAdv(root: HTMLElement, story: unknown, options: Options = {}) {
  const { title, pages } = readStory(story, document.baseURI)
  const index = options.initialIndex ?? 0
  if (!pages[index]) throw new RangeError('起始页无效')
  const [pos, setPos] = createSignal<Position>({index, page: pages[index], total: pages.length, boundary: true})
  const [complete, setComplete] = createSignal(false)
  const [auto, setAuto] = createSignal(false)
  const [rows, setRows] = createSignal<Page[]>([])
  const page = () => pos().page
  const count = () => (pos().index + 1) + ' / ' + pos().total
  const cue = () => !complete() ? '' : pos().index === pos().total - 1
    ? (options.onEnd ? '›' : '完') : pos().boundary ? '»' : '⌄'
  const reduced = matchMedia('(prefers-reduced-motion: reduce)')
  const portrait = matchMedia('(orientation: portrait)')
  const orientation: (ScreenOrientation & { lock?: (mode: 'landscape') => Promise<void> }) | null = matchMedia('(pointer: coarse)').matches ? screen.orientation : null
  const originalTabIndex = root.getAttribute('tabindex')
  const log = createDialog()
  let speed!: HTMLSelectElement, art!: HTMLDivElement, words!: HTMLDivElement
  let player: Playback, hidden = false, suspended = false

  function toggleText() {
    hidden = !hidden
    root.focus({ preventScroll: true })
    root.classList.toggle('adv-hidden', hidden)
    player.wake()
  }
  function closeLog() {
    setRows([])
    root.focus({ preventScroll: true })
    player.wake()
  }
  function history() {
    if (log.isOpen()) return
    player.setAuto(false)
    setRows(pages.slice(0, pos().index + 1))
    log.show('end')
  }
  const commands = {
    advance: () => player.advance(), back: () => player.back(), replay: () => player.replay(),
    history, hide: toggleText,
    auto: () => { player.setAuto(!auto()); player.wake() }
  }
  function keydown(event: KeyboardEvent) {
    if (suspended || portrait.matches || log.isOpen() || event.altKey || event.ctrlKey || event.metaKey || event.target === speed) return
    if (event.target instanceof HTMLButtonElement && ['Enter', 'Space'].includes(event.code)) return
    const keys: Record<string, () => void> = {
      ArrowLeft: commands.back, ArrowRight: commands.advance, Space: commands.advance,
      Enter: commands.advance, KeyH: toggleText, KeyL: history
    }
    const fn = keys[event.code]
    if (fn) { event.preventDefault(); if (!event.repeat) fn() }
  }

  function View() {
    const controller = new AbortController()
    const { signal } = controller
    root.addEventListener('keydown', keydown, {signal})
    document.addEventListener('visibilitychange', () => player.wake(), {signal})
    portrait.addEventListener('change', () => {
      if (portrait.matches && log.isOpen()) log.close()
      player.wake()
    }, {signal})
    onCleanup(() => {
      controller.abort()
      player?.destroy()
      if (orientation?.unlock) {
        try { orientation.unlock() } catch { /* orientation permissions may change */ }
      }
      root.classList.remove('adv', 'adv-hidden', 'adv-silent')
      if (originalTabIndex === null) root.removeAttribute('tabindex')
      else root.setAttribute('tabindex', originalTabIndex)
      for (const key of ['page', 'index', 'complete', 'turn', 'ready']) delete root.dataset[key]
    })
    return <>
      <div class="adv-rotate" role="status">
        <Icon path="M4 6h16v12H4z M17 11v2 M9 3h5l-2-2 M15 21h-5l2 2"/>
        <strong>请横屏阅读</strong>
        <span>旋转设备或加宽窗口后继续</span>
      </div>
      <div class="adv-stage" data-action="advance" onClick={() => commands.advance()} role="button" tabindex="0" aria-label="完成当前页或翻页">
        <div class="adv-art" ref={art}></div>
        <div class="adv-box">
          <strong class="adv-name" hidden={!page().speaker || page().silent}>{page().speaker}</strong>
          <div class="adv-line" ref={words}></div>
          <span class="adv-cue" aria-hidden="true">{cue()}</span>
        </div>
      </div>
      <header class="adv-head">
        <div><b>NEKOS</b><span class="adv-title">{options.interaction ? (page().turn ? '第 ' + page().turn + ' 轮' : '开场') + '　' + count() : title}</span></div>
        <button data-action="history" onClick={() => commands.history()}><Icon path="M4 5h16v14H4z M8 9h8 M8 13h5"/>回看</button>
      </header>
      <footer class="adv-tools">
        <div class="adv-counter">第 {page().turn} 轮　 ·　{count()}</div>
        <nav>
          <button data-action="back" onClick={() => commands.back()} disabled={!pos().index && !options.onEarlier}><Icon path="M15 6l-6 6 6 6"/>上页</button>
          <button data-action="replay" onClick={() => commands.replay()}><Icon path="M4 4v6h6 M4 10a8 8 0 1 1 1 7"/>重播</button>
          <button data-action="auto" onClick={() => commands.auto()} aria-pressed={auto()} disabled={pos().boundary}><Icon path="M6 4l13 8-13 8z"/>自动</button>
          <span class="adv-speed">
            <select ref={speed} onChange={() => root.focus({preventScroll: true})} data-speed="" aria-label="打字速度">
              <option value="slow">慢速</option><option value="normal">标准</option>
              <option value="fast">快速</option><option value="instant">即时</option>
            </select>
            <Icon path="M6 9l6 6 6-6"/>
          </span>
          <button data-action="hide" onClick={() => commands.hide()}><Icon path="M2 12c5-9 15-9 20 0-5 9-15 9-20 0z M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0"/>隐藏</button>
        </nav>
        <Show when={options.interaction}>{controls =>
          <button id="reply" disabled={controls().locked()} onClick={options.onEnd}>
            <Icon path="M4 20l4-1L20 7l-3-3L5 16z M14 7l3 3"/>回复
          </button>
        }</Show>
      </footer>
      <log.View id="adv-log" title="故事回看" onClose={closeLog}
        actions={options.interaction?.historyActions({close: log.close})}>
        <section>
          <For each={rows()}>{(p, i) => <>
            <Show when={p.turn !== pages[i() - 1]?.turn && p.player}><p>你　{p.player}</p></Show>
            <button data-page-index={i()} onClick={() => { log.close(); player.goTo(i()) }}>
              {(p.speaker ? p.speaker + '：' : '') + (p.text || '……')}
            </button>
          </>}</For>
        </section>
      </log.View>
    </>
  }

  root.replaceChildren()
  root.classList.add('adv')
  root.tabIndex = -1
  const dispose = render(View, root)
  const getSpeed = () => speed.value as Speed
  speed.value = options.speed ?? 'normal'
  player = createPlayback(title, pages, {
    art, words, speed: getSpeed, reduced: () => reduced.matches,
    paused: () => suspended || hidden || log.isOpen() || document.hidden || portrait.matches,
    visible: () => !hidden,
    showText() { hidden = false; root.classList.remove('adv-hidden') },
    onPage(position) {
      setPos(position)
      root.dataset.page = position.page.id
      root.dataset.turn = String(position.page.turn)
      root.dataset.index = String(position.index)
      root.classList.toggle('adv-silent', position.page.silent)
    },
    onComplete(value) {
      setComplete(value)
      root.dataset.complete = String(value)
    },
    onAuto: setAuto, onEnd: options.onEnd, onEarlier: options.onEarlier
  })
  try {
    player.start(index)
    root.dataset.ready = 'yes'
  } catch (error) {
    dispose()
    throw error
  }
  if (orientation?.lock) {
    try { orientation.lock('landscape').catch(() => {}) } catch { /* CSS rotation prompt stays active */ }
  }
  const { advance, back, replay, goTo, latest, append, current } = player
  return { advance, back, replay, goTo, latest, append, current, speed: getSpeed,
    suspend(value: boolean) { suspended = value; player.wake() }, destroy: dispose }
}
