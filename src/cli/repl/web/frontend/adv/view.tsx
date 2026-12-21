import { createMemo, createSignal, For, on, onCleanup, Show, type Component } from 'solid-js'
import { render } from 'solid-js/web'
import { createDialog } from '../dialog.tsx'
import { readPreference, writePreference } from '../preferences.ts'
import { createPlayback, pageAction, pageCue, pageText, type Bookmark, type Playback, type Position, type Speed } from './playback.ts'
import { readStory, type Page } from './story.ts'

function Icon(props: { path: string }) {
  return <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true" fill="none"
    stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
    <path d={props.path}/>
  </svg>
}

export type Options = {
  initialIndex?: number
  bookmark?: Bookmark
  log?: {distance: number}
  speed?: Speed
  onEnd?: () => void
  onEarlier?: () => void
  interaction?: {
    locked: () => boolean
    loading?: () => boolean
    onRead?: () => void
    onTurn?: (turn: number) => void
    onFork?: (turn: number) => void
    onText?: () => void
    historyActions: Component<{close: () => void}>
  }
}

function turnLabel(turn: number) {
  return turn ? '第 ' + turn + ' 回合' : '开场'
}

function preferredSpeed(reduced: boolean): Speed {
  const saved = readPreference('adv-speed')
  if (saved === 'slow' || saved === 'normal' || saved === 'fast' || saved === 'instant') return saved
  return reduced ? 'instant' : 'normal'
}

export function mountAdv(root: HTMLElement, story: unknown, options: Options = {}) {
  const { title, pages } = readStory(story, document.baseURI)
  const index = options.initialIndex ?? 0
  if (!pages[index]) throw new RangeError('起始页无效')
  const host = options.interaction
  const [pos, setPos] = createSignal<Position>({index, page: pages[index], total: pages.length, boundary: true})
  const [complete, setComplete] = createSignal(false)
  const [auto, setAuto] = createSignal(false)
  const [more, setMore] = createSignal(false)
  const [unread, setUnread] = createSignal(false)
  const [rows, setRows] = createSignal<Page[]>([])
  const page = () => pos().page
  const playerAction = () => pageAction(page()) !== null
  const latestTurn = () => pages[pos().total - 1].turn
  const earlier = () => page().turn !== latestTurn()
  const loading = () => !!host?.loading?.()
  const cue = () => {
    if (more()) return '下滑继续'
    if (!complete()) return '点按补全'
    return pageCue(pos(), host?.locked() ? '请稍候' : options.onEnd ? '本回合结束' : '完')
  }
  const reduced = matchMedia('(prefers-reduced-motion: reduce)')
  const portrait = matchMedia('(orientation: portrait)')
  const orientation: (ScreenOrientation & { lock?: (mode: 'landscape') => Promise<void> }) | null = matchMedia('(pointer: coarse)').matches ? screen.orientation : null
  const originalTabIndex = root.getAttribute('tabindex')
  const log = createDialog()
  const guide = createDialog()
  let speed!: HTMLSelectElement, art!: HTMLDivElement, words!: HTMLDivElement
  let player: Playback, hidden = false, suspended = false, disposed = false
  let down: {x: number, y: number} | undefined
  const focusStage = () => root.focus({preventScroll: true})

  // A text selection can end with a regular click, including inside the log.
  function dragStart(event: PointerEvent) {
    down = {x: event.clientX, y: event.clientY}
    if (event.target === words) player.setAuto(false)
  }
  function selected(event: MouseEvent) {
    if (!event.detail) return false
    const start = down
    down = undefined
    const selection = document.getSelection()
    return (start && Math.hypot(event.clientX - start.x, event.clientY - start.y) > 6) ||
      (selection && !selection.isCollapsed && root.contains(selection.anchorNode))
  }

  function toggleText() {
    hidden = !hidden
    focusStage()
    root.classList.toggle('adv-hidden', hidden)
    player.wake()
  }
  function closed() {
    setRows([])
    if (!suspended) focusStage()
    player.wake()
  }
  function resumeReading() {
    if (log.isOpen()) log.close()
    host?.onRead?.()
  }
  function history(previous?: Options['log']) {
    if (log.isOpen()) return
    player.setAuto(false)
    setRows(pages.slice(0, player.furthest() + 1))
    log.show('end')
    if (previous) {
      const body = root.querySelector<HTMLElement>('#adv-log .dialog-body')!
      body.scrollTop = body.scrollHeight - previous.distance
      const top = body.getBoundingClientRect().top
      for (const row of body.querySelectorAll<HTMLButtonElement>('[data-page-index]')) {
        if (row.getBoundingClientRect().bottom <= top) continue
        row.focus({preventScroll:true})
        break
      }
      return
    }
    const current = root.querySelector<HTMLButtonElement>('#adv-log [aria-current=page]')
    current?.focus({preventScroll: true})
    if (pos().index < player.furthest()) current?.scrollIntoView({block:'center'})
  }
  const commands = {
    advance: () => player.advance(),
    back: () => { if (!loading() || pos().index > 0) player.back() },
    replay: () => player.replay(),
    guide: () => { guide.show('start'); player.wake() },
    history: () => history(), hide: toggleText,
    auto: () => { player.setAuto(!auto()); player.wake() }
  }
  function keydown(event: KeyboardEvent) {
    if (suspended || portrait.matches || log.isOpen() || guide.isOpen() || event.altKey || event.ctrlKey ||
        event.metaKey || event.isComposing || event.target === speed) return
    if (event.target instanceof HTMLButtonElement && ['Enter', 'Space'].includes(event.code)) return
    const keys: Record<string, () => void> = {
      ArrowLeft: commands.back, ArrowRight: commands.advance, Space: commands.advance,
      Enter: commands.advance, KeyH: toggleText, KeyL: history
    }
    const fn = keys[event.code]
    if (fn) { event.preventDefault(); if (!event.repeat) fn() }
  }

  function Tools() {
    const autoReason = () => more() ? '读完本页长文后可恢复自动' :
      pos().boundary ? '自动播放到本回合结束' : auto() ? '暂停自动播放' : '自动播放本回合'
    return <footer class="adv-tools" onClick={e => e.stopPropagation()}>
      <nav aria-label="播放控制">
        <button data-action="back" title="上一页 (←)" aria-keyshortcuts="ArrowLeft" onClick={commands.back}
          disabled={!pos().index && (!options.onEarlier || loading())}>
          <Icon path="M15 6l-6 6 6 6"/>{loading() && !pos().index ? '加载中' : '上页'}
        </button>
        <button data-action="replay" onClick={commands.replay} title="重新播放本页">
          <Icon path="M4 4v6h6 M4 10a8 8 0 1 1 1 7"/>重播
        </button>
        <button data-action="auto" onClick={commands.auto} aria-pressed={auto()} disabled={pos().boundary || more()}
          title={autoReason()} aria-description={autoReason()}>
          <Icon path={auto() ? 'M8 5v14 M16 5v14' : 'M6 4l13 8-13 8z'}/>{auto() ? '暂停' : '自动'}
        </button>
        <span class="adv-speed">
          <select ref={speed} onChange={() => { writePreference('adv-speed', speed.value); player.wake() }} data-speed="" aria-label="打字速度">
            <option value="slow">慢速</option><option value="normal">标准</option>
            <option value="fast">快速</option><option value="instant">即时</option>
          </select>
          <Icon path="M6 9l6 6 6-6"/>
        </span>
        <button data-action="hide" title="隐藏或恢复界面 (H)" aria-keyshortcuts="H" onClick={commands.hide}>
          <Icon path="M2 12c5-9 15-9 20 0-5 9-15 9-20 0z M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0"/>隐藏
        </button>
      </nav>
      <Show when={host}>{controls =>
        <button id="reply" disabled={controls().locked()} onClick={options.onEnd}
          title={earlier() ? '回复会接在第 ' + latestTurn() + ' 回合后' : undefined}
          aria-label={earlier() ? '回复，接续第 ' + latestTurn() + ' 回合' : '回复'}>
          <Icon path="M4 20l4-1L20 7l-3-3L5 16z M14 7l3 3"/>回复
        </button>
      }</Show>
    </footer>
  }

  function View() {
    const controller = new AbortController()
    const { signal } = controller
    root.addEventListener('keydown', keydown, {signal})
    document.addEventListener('visibilitychange', () => player.wake(), {signal})
    portrait.addEventListener('change', () => {
      if (portrait.matches) {
        if (log.isOpen()) log.close()
        if (guide.isOpen()) guide.close()
      }
      player.wake()
    }, {signal})
    onCleanup(() => {
      disposed = true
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

    // Each committed turn arrives whole. Its local page numbers stay fixed
    // when older history is loaded or another turn is appended.
    const turn = createMemo(() => page().turn)
    const span = createMemo(on(turn, turn => {
      let first = pos().index, last = first
      while (first > 0 && pages[first - 1].turn === turn) first--
      while (last + 1 < pos().total && pages[last + 1].turn === turn) last++
      return {first, last}
    }))
    const label = () => turnLabel(page().turn) + ' · ' + (pos().index - span().first + 1) + '/' + (span().last - span().first + 1)
    return <>
      <div class="adv-rotate" role="status">
        <Icon path="M4 6h16v12H4z M17 11v2 M9 3h5l-2-2 M15 21h-5l2 2"/>
        <strong>请横屏阅读</strong>
        <span>旋转设备或加宽窗口后继续</span>
        <Show when={host?.onText}><button onClick={host?.onText}>切换到文字阅读</button></Show>
      </div>
      <div class="adv-stage" data-action="advance" onPointerDown={dragStart}
        onClick={event => { if (!suspended && !selected(event)) commands.advance() }}>
        <div class="adv-art" ref={art}></div>
        <button class="adv-advance" aria-label="完成当前页或翻页" aria-keyshortcuts="Space ArrowRight"/>
        <div class="adv-box">
          <div class="adv-heading">
            <div class="adv-who" hidden={page().silent} classList={{
              'is-player': page().origin === 'input', 'is-narration': !page().speaker && page().origin !== 'input'
            }}>
              <Show when={page().origin === 'input'}><span>{playerAction() ? '你的动作' : '你'}</span></Show>
              <strong class="adv-name" hidden={!page().speaker}>{page().speaker}</strong>
              <Show when={!page().speaker && page().origin !== 'input'}><span>旁白</span></Show>
            </div>
            <Tools/>
          </div>
          <div class="adv-line" classList={{'is-action': playerAction()}} ref={words} aria-hidden="true" onScroll={() => player.measure()}/>
          <span class="adv-cue" classList={{'has-more': more()}}>{cue()}</span>
          <span class="adv-announcement" role="status" aria-atomic="true">
            {complete() && [label(), page().origin === 'input' ? '你的输入' : '', page().speaker, pageText(page())].filter(Boolean).join('，')}
          </span>
        </div>
        <span class="adv-restore">点按画面或按 H 恢复</span>
      </div>
      <header class="adv-head">
        <div><b>NEKOS</b><span class="adv-title">{host ? label() : title}</span>
          <Show when={!host}><span class="adv-counter">{label()}</span></Show>
        </div>
        <nav aria-label="阅读导航">
          <Show when={host && unread()}>
            <button data-action="latest" class="adv-new" onClick={() => { resumeReading(); player.latest() }}>新回合</button>
          </Show>
          <button data-action="guide" aria-label="阅读帮助" title="阅读帮助" onClick={commands.guide}>
            <Icon path="M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M9 9a3 3 0 1 1 5 2l-2 2v1 M12 17v.1"/>
          </button>
          <button data-action="history" title="回看 (L)" aria-keyshortcuts="L" onClick={commands.history}>
            <Icon path="M4 5h16v14H4z M8 9h8 M8 13h5"/>回看
          </button>
        </nav>
      </header>
      <log.View id="adv-log" title="故事回看" onClose={closed}
        status={<Show when={earlier() && host?.onFork}>
          <div class="adv-log-target">
            <span>{unread() ? '已有新回合 · ' : ''}正在回看{turnLabel(page().turn)}</span>
            <button data-action="fork" disabled={host?.locked()}
              onClick={() => { resumeReading(); host?.onFork?.(page().turn) }}>从此分叉</button>
          </div>
        </Show>}
        actions={host?.historyActions({close: resumeReading})}>
        <section>
          <For each={rows()}>{(p, i) => <>
            <Show when={p.turn !== pages[i() - 1]?.turn}>
              <h3>{turnLabel(p.turn)}</h3>
              <Show when={p.player}><p>你　{p.player}</p></Show>
            </Show>
            <button data-page-index={i()} classList={{'is-action': pageAction(p) !== null}} aria-current={i() === pos().index ? 'page' : undefined}
              onPointerDown={dragStart} onClick={event => {
                if (selected(event)) return
                resumeReading()
                player.goTo(i())
              }}>
              <Show when={p.origin === 'input'}><span>{pageAction(p) ? '你的动作' : '你'}</span></Show>
              {(p.speaker ? p.speaker + '：' : '') + pageText(p)}
            </button>
          </>}</For>
        </section>
      </log.View>
      <guide.View id="adv-guide" title="阅读帮助" onClose={closed}>
        <p>点按画面、按空格或 → 补全本页，再按一次翻页。长对白可滑动或点按向下读。</p>
        <p>按 ← 回到上页。按 L 回看已读内容，按 H 或点「隐藏」欣赏背景，点按画面可恢复。</p>
        <p>「自动」在本回合末或遇到长对白时停止。速度菜单可选「即时」显示完整台词。</p>
        <Show when={host}>
          <p>「回复」始终续写最新回合。在「回看」里可以回到最新进度，也能从正在阅读的旧回合分叉。背景暂不可用时，可稍后重新播放本页。</p>
        </Show>
      </guide.View>
    </>
  }

  root.replaceChildren()
  root.classList.add('adv')
  root.tabIndex = -1
  const dispose = render(View, root)
  const getSpeed = () => speed.value as Speed
  speed.value = options.speed ?? preferredSpeed(reduced.matches)
  player = createPlayback(title, pages, {
    art, words, speed: getSpeed, reduced: () => reduced.matches,
    paused: () => suspended || hidden || log.isOpen() || guide.isOpen() || document.hidden || portrait.matches,
    visible: () => !hidden,
    showText() { hidden = false; root.classList.remove('adv-hidden') },
    onPage(position) {
      const focused = document.activeElement
      const controlled = focused instanceof HTMLButtonElement && root.contains(focused)
      if (position.page.turn === pages[position.total - 1].turn) setUnread(false)
      else if (position.total > pos().total) setUnread(true)
      if (position.index !== pos().index) setComplete(false)
      setPos(position)
      host?.onTurn?.(position.page.turn)
      root.dataset.page = position.page.id
      root.dataset.turn = String(position.page.turn)
      root.dataset.index = String(position.index)
      root.classList.toggle('adv-silent', position.page.silent)
      if (controlled && (focused.disabled || !focused.isConnected)) focusStage()
    },
    onComplete(value) {
      setComplete(value)
      root.dataset.complete = String(value)
    },
    onOverflow(value) {
      const focused = document.activeElement
      setMore(value)
      if (focused instanceof HTMLButtonElement && root.contains(focused) && focused.disabled) focusStage()
    },
    onAuto: setAuto, onEnd: options.onEnd, onEarlier: options.onEarlier
  })
  const observer = new ResizeObserver(() => player.measure())
  try {
    player.start(index, options.bookmark)
    observer.observe(words)
    root.dataset.ready = 'yes'
    if (options.log) queueMicrotask(() => { if (!disposed && !portrait.matches) history(options.log) })
  } catch (error) {
    dispose()
    throw error
  }
  if (orientation?.lock) {
    try { orientation.lock('landscape').catch(() => {}) } catch { /* CSS rotation permissions vary. */ }
  }
  const { advance, back, replay, goTo, latest, append, current, bookmark } = player
  // Never reveal the undisplayed end of a line when opening the composer.
  function excerpt() {
    const text = words.textContent?.trim()
    if (!text || page().silent) return ''
    const label = playerAction() ? '你的动作' : page().origin === 'input' ? '你' : page().speaker || '旁白'
    return label + ' · ' + text
  }
  return { advance, back, replay, goTo, latest, append, current, bookmark, speed: getSpeed,
    excerpt,
    suspend(value: boolean) { suspended = value; player.wake() },
    destroy() { observer.disconnect(); dispose() } }
}
