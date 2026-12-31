import { createEffect, createMemo, createSignal, For, onFlush, onSettled, Show, untrack, type Component } from 'solid-js'
import { render } from '@solidjs/web'
import { createDialog } from '../ui/Dialog.tsx'
import { storyTimeParts } from '../format.ts'
import { readPreference, writePreference } from '../display.ts'
import { Button } from '../ui/Button.tsx'
import { Icon } from '../ui/Icon.tsx'
import { HistoryEntry, HistoryHeading } from './History.tsx'
import historyStyles from './History.module.css'
import { ReadingHelp } from './ReadingHelp.tsx'
import { pendingLine } from './pages.ts'
import { createPlayback, pageCue, type Bookmark, type Playback, type Position, type Speed } from './playback.ts'
import { pageAction, pageText } from './line.ts'
import { readStory, type Page } from './story.ts'
import type { IdleSession } from './idle.ts'
import type { ImagePool } from './images.ts'
import type { BackgroundState } from '../protocol/boundary.ts'

export type Suspension = 'reading' | 'all' | null

export type Options = {
  images?: {pool: ImagePool, state: BackgroundState}
  idleSession?: IdleSession
  initialIndex?: number
  initialReply?: boolean
  initialSettled?: boolean
  bookmark?: Bookmark
  log?: {distance: number}
  speed?: Speed
  onEnd?: () => void
  onEarlier?: () => void
  interaction?: {
    locked: () => boolean
    pendingReply: () => string | undefined
    loading?: () => boolean
    onRead?: () => void
    onTurn?: (turn: number) => void
    onHidden?: (hidden: boolean) => void
    turnTime: (turn: number) => string | null | undefined
    onFork?: (turn: number) => void
    onText?: () => void
    onIdeas: () => void
    onHistoryClose: () => void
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
  const [lineVisible, setLineVisible] = createSignal(true)
  const [auto, setAuto] = createSignal(false)
  const [more, setMore] = createSignal(false)
  const lastRead = options.bookmark?.furthest
  const [unread, setUnread] = createSignal(lastRead !== undefined &&
    pages.some(p => p.id === lastRead && p.turn < pages.at(-1)!.turn))
  const [rows, setRows] = createSignal<Page[]>([])
  const page = () => pos().page
  const latestTurn = () => pages[pos().total - 1].turn
  const earlier = () => page().turn !== latestTurn()
  const loading = () => !!host?.loading?.()
  const cue = (pending: boolean) => {
    if (pending) return '等待续写'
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
  let player: Playback, hidden = false, suspended: Suspension = null, disposed = false
  let pendingWords: HTMLDivElement | undefined
  let down: {x: number, y: number} | undefined
  const focusStage = () => root.focus({preventScroll: true})

  // Playback can disable the focused control or remove it entirely. Wait
  // for the DOM update without flushing on every frame or stealing new focus.
  function restoreFocus(button: Element | null) {
    if (!(button instanceof HTMLButtonElement) || !root.contains(button)) return
    onSettled(() => {
      if (!disposed && (button.disabled || !button.isConnected) &&
          (document.activeElement === button || document.activeElement === document.body)) focusStage()
    })
  }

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
    host?.onHidden?.(hidden)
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
  function logPosition() {
    if (!log.isOpen()) return
    const body = log.scrollElement()
    return {distance: body.scrollHeight - body.scrollTop}
  }
  function selectPage(index: number, event: MouseEvent) {
    if (selected(event)) return
    resumeReading()
    player.goTo(index)
  }
  function history(previous?: Options['log']) {
    if (log.isOpen()) return
    player.setAuto(false)
    setRows(pages.slice(0, player.furthest() + 1))
    log.show('end')
    player.wake()
    const body = log.scrollElement()
    if (previous) {
      body.scrollTop = body.scrollHeight - previous.distance
      const top = body.getBoundingClientRect().top
      for (const row of body.querySelectorAll<HTMLButtonElement>('[data-page-index]')) {
        if (row.getBoundingClientRect().bottom <= top) continue
        row.focus({preventScroll:true})
        break
      }
      return
    }
    const current = body.querySelector<HTMLButtonElement>('[aria-current=page]')
    current?.focus({preventScroll: true})
    if (pos().index < player.furthest()) current?.scrollIntoView({block:'center'})
  }
  const commands = {
    advance: () => {
      if (!pendingWords || hidden) player.advance()
      else pendingWords.scrollBy(0, pendingWords.clientHeight)
    },
    back: () => {
      if (pendingWords) resumeReading()
      else if (!loading() || pos().index > 0) player.back()
    },
    replay: () => player.replay(),
    guide: () => { guide.show('start'); player.wake() },
    history: () => history(), hide: toggleText,
    auto: () => { player.setAuto(!auto()); player.wake() },
    ideas: () => {
      if (!host) return
      player.silence()
      host.onIdeas()
    },
    reply: () => {
      if (host?.locked() || !options.onEnd) return
      player.silence()
      options.onEnd()
    }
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

  function StoryTime(props: {turn: number}) {
    return <Show when={host?.turnTime(props.turn)} keyed>{value => {
      const parts = storyTimeParts(value)
      return <time datetime={value} title={'剧情时间 · ' + value}>
        <Show when={parts}><span>{parts?.date} </span></Show>{parts?.clock ?? value}
      </time>
    }}</Show>
  }

  function Tools(props: {pending: boolean}) {
    const autoReason = () => more() ? '读完本页长文后可恢复自动' :
      pos().boundary ? '自动播放到本回合结束' : auto() ? '暂停自动播放' : '自动播放本回合'
    return <footer class="adv-tools" onClick={e => e.stopPropagation()}>
      <nav aria-label="播放控制">
        <button data-action="back" title="上一页 (←)" aria-keyshortcuts="ArrowLeft" onClick={commands.back}
          disabled={!props.pending && !pos().index && (!options.onEarlier || loading())}>
          <Icon name="back"/>{loading() && !pos().index ? '加载中' : '上页'}
        </button>
        <button data-action="replay" onClick={commands.replay} disabled={props.pending} title="重新播放本页">
          <Icon name="replay"/>重播
        </button>
        <button data-action="auto" onClick={commands.auto} aria-pressed={auto() ? 'true' : 'false'} disabled={props.pending || pos().boundary || more()}
          title={autoReason()} aria-description={autoReason()}>
          <Icon name={auto() ? 'pause' : 'play'}/>{auto() ? '暂停' : '自动'}
        </button>
        <span class="adv-speed">
          <select ref={speed} onChange={() => { writePreference('adv-speed', speed.value); player.wake() }} data-speed="" aria-label="打字速度">
            <option value="slow">慢速</option><option value="normal">标准</option>
            <option value="fast">快速</option><option value="instant">即时</option>
          </select>
          <Icon name="collapse"/>
        </span>
        <button data-action="hide" title="隐藏或恢复界面 (H)" aria-keyshortcuts="H" onClick={commands.hide}>
          <Icon name="hide"/>隐藏
        </button>
      </nav>
      {host && <>
        <button id="adv-ideas" onClick={commands.ideas} title="查看或生成建议">建议</button>
        <button id="reply" disabled={host.locked()} onClick={commands.reply}
          title={earlier() ? '回复会接在第 ' + latestTurn() + ' 回合后' : undefined}
          aria-label={earlier() ? '回复，接续第 ' + latestTurn() + ' 回合' : '回复'}>
          <Icon name="edit"/>回复
        </button>
      </>}
    </footer>
  }

  function View() {
    // Preserve the committed text node, scroll anchor and playback cursor
    // underneath the temporary line. A status refresh must not replay it.
    const pending = createMemo(() => pendingLine(host?.pendingReply()))
    const line = () => pending() ?? page()
    const playerAction = () => pageAction(line()) !== null
    createEffect(pending, preview => {
      if (!preview) pendingWords = undefined
      onFlush(() => {
        if (disposed || !player) return
        if (preview) player.setAuto(false)
        player.wake()
      })
    })
    onSettled(() => {
      const controller = new AbortController()
      const { signal } = controller
      root.addEventListener('keydown', keydown, {signal})
      document.addEventListener('visibilitychange', () => player.wake(), {signal})
      reduced.addEventListener('change', () => player.wake(), {signal})
      portrait.addEventListener('change', () => {
        if (portrait.matches) {
          if (log.isOpen()) log.close()
          if (guide.isOpen()) guide.close()
        }
        player.wake()
      }, {signal})
      return () => {
        disposed = true
        controller.abort()
        player?.destroy()
        if (orientation?.unlock) {
          try { orientation.unlock() } catch { /* orientation permissions may change */ }
        }
        root.classList.remove('adv', 'adv-hidden', 'adv-silent')
        host?.onHidden?.(false)
        if (originalTabIndex === null) root.removeAttribute('tabindex')
        else root.setAttribute('tabindex', originalTabIndex)
        for (const key of ['page', 'index', 'complete', 'turn', 'ready']) delete root.dataset[key]
      }
    })

    // Each committed turn arrives whole. Its local page numbers stay fixed
    // when older history is loaded or another turn is appended.
    const turn = createMemo(() => page().turn)
    const span = createMemo(() => {
      const current = turn()
      const {index, total} = untrack(pos)
      let first = index, last = first
      while (first > 0 && pages[first - 1].turn === current) first--
      while (last + 1 < total && pages[last + 1].turn === current) last++
      return {first, last}
    })
    const label = () => turnLabel(page().turn) + ' · ' + (pos().index - span().first + 1) + '/' + (span().last - span().first + 1)
    return <>
      <div class="adv-rotate" role="status">
        <Icon name="rotate"/>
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
            <div hidden={line().silent} style={{visibility: pending() || lineVisible() ? undefined : 'hidden'}} class={['adv-who', {
              'is-player': line().origin === 'input', 'is-narration': !line().speaker && line().origin !== 'input'
            }]}>
              <Show when={line().origin === 'input'}><span>{playerAction() ? '你的动作' : '你'}</span></Show>
              <strong class="adv-name" hidden={!line().speaker}>{line().speaker}</strong>
              <Show when={!line().speaker && line().origin !== 'input'}><span>旁白</span></Show>
            </div>
            <Tools pending={!!pending()}/>
          </div>
          <Show when={pending()} keyed>{preview =>
            <div class={['adv-line', {'is-action': playerAction()}]} ref={el => { pendingWords = el }}
              data-pending-reply="" role="status">{pageText(preview)}</div>
          }</Show>
          <div hidden={!!pending()} class={{'adv-line': !pending(), 'is-action': playerAction()}}
            ref={words} aria-hidden="true" onScroll={() => player.measure()}/>
          <span class={['adv-cue', {'has-more': !pending() && more(), 'next-page': !pending() && complete() && !more() && !pos().boundary}]}>
            <span>{cue(!!pending())}</span>
          </span>
          <span class="adv-announcement" role="status" aria-atomic="true">
            {!pending() && complete() && [label(), page().origin === 'input' ? '你的输入' : '', page().speaker, pageText(page())].filter(Boolean).join('，')}
          </span>
        </div>
        <span class="adv-restore">点按画面或按 H 恢复</span>
      </div>
      <header class="adv-head">
        <div><b>NEKOS</b><span class="adv-title">{pending() ? '你的回复' : host ? label() : title}</span>
          <StoryTime turn={pending() ? latestTurn() : turn()}/>
          <Show when={!host}><span class="adv-counter">{label()}</span></Show>
        </div>
        <nav aria-label="阅读导航">
          <Show when={host && unread()}>
            <button data-action="latest" class="adv-new" onClick={() => { resumeReading(); player.latest() }}>新回合</button>
          </Show>
          <button data-action="history" title="回看 (L)" aria-keyshortcuts="L" onClick={commands.history}>
            <Icon name="history"/>回看
          </button>
          <button data-action="guide" aria-label="阅读帮助" title="阅读帮助" onClick={commands.guide}>
            <Icon name="guide"/>
          </button>
        </nav>
      </header>
      <log.View id="adv-log" title="故事回看" theme="adv" size="wide"
        onClose={() => { closed(); host?.onHistoryClose() }}
        status={<Show when={earlier() && host?.onFork}>
          <div class={historyStyles.target}>
            <span>{unread() ? '已有新回合 · ' : ''}正在回看{turnLabel(page().turn)}</span>
            <Button variant="outline" size="sm" data-action="fork" disabled={host?.locked()}
              onClick={() => { resumeReading(); host?.onFork?.(page().turn) }}>从此分叉</Button>
          </div>
        </Show>}
        actions={host?.historyActions({close: resumeReading})}>
        <section>
          <For each={rows()}>{(p, i) => <>
            <Show when={p.turn !== pages[i() - 1]?.turn}>
              <HistoryHeading title={turnLabel(p.turn)} time={host?.turnTime(p.turn)} player={p.player}/>
            </Show>
            <HistoryEntry index={i()} speaker={p.speaker} text={pageText(p)} current={i() === pos().index}
              kind={p.origin === 'input' ? (pageAction(p) ? 'action' : 'input') : p.speaker ? 'speech' : 'narration'}
              onPointerDown={dragStart} onSelect={selectPage}/>
          </>}</For>
        </section>
      </log.View>
      <guide.View id="adv-guide" title="阅读帮助" theme="adv" onClose={closed}>
        <ReadingHelp interactive={!!host}/>
      </guide.View>
    </>
  }

  root.replaceChildren()
  root.classList.add('adv')
  root.tabIndex = -1
  const dispose = render(View, root)
  const getSpeed = () => speed.value as Speed
  speed.value = options.speed ?? preferredSpeed(reduced.matches)
  const idlePaused = () => suspended === 'all' || log.isOpen() || guide.isOpen() || document.hidden || portrait.matches
  player = createPlayback(title, pages, {
    imagePool: options.images?.pool, idleSession: options.idleSession,
    art, words, speed: getSpeed, reduced: () => reduced.matches,
    paused: () => suspended !== null || idlePaused() || !!pendingWords || hidden,
    idlePaused,
    visible: () => !hidden,
    showText() { hidden = false; root.classList.remove('adv-hidden'); host?.onHidden?.(false) },
    onPage(position) {
      const focused = document.activeElement
      if (position.page.turn === pages[position.total - 1].turn) setUnread(false)
      else if (position.total > pos().total) setUnread(true)
      if (position.index !== pos().index) setComplete(false)
      setPos(position)
      host?.onTurn?.(position.page.turn)
      root.dataset.page = position.page.id
      root.dataset.turn = String(position.page.turn)
      root.dataset.index = String(position.index)
      root.classList.toggle('adv-silent', position.page.silent)
      restoreFocus(focused)
    },
    onComplete(value) {
      setComplete(value)
      root.dataset.complete = String(value)
    },
    onOverflow(value) {
      const focused = document.activeElement
      setMore(value)
      if (value) restoreFocus(focused)
    },
    onLineVisible: setLineVisible, onAuto: setAuto, canEnd: () => !host?.locked(), onEnd: options.onEnd, onEarlier: options.onEarlier
  })
  let artVisible = false
  const observer = new ResizeObserver(entries => {
    for (const entry of entries) {
      if (entry.target === words) player.measure()
      else if (entry.target === art) {
        const shown = art.offsetWidth > 0
        if (shown !== artVisible) {
          artVisible = shown
          player.wake()
        }
      }
    }
  })
  try {
    if (options.images) player.syncBackgrounds(options.images.state)
    if (options.initialReply && pages[index].origin === 'input') player.goTo(index, 'reply')
    else player.start(index, options.bookmark, options.initialSettled)
    observer.observe(words)
    observer.observe(art)
    root.dataset.ready = 'yes'
    if (options.log) queueMicrotask(() => { if (!disposed && !portrait.matches) history(options.log) })
  } catch (error) {
    dispose()
    throw error
  }
  if (orientation?.lock) {
    try { orientation.lock('landscape').catch(() => {}) } catch { /* CSS rotation permissions vary. */ }
  }
  const { advance, back, replay, goTo, latest, append, current, bookmark, syncBackgrounds, silence } = player
  return { advance, back, replay, goTo, latest, append, current, bookmark, syncBackgrounds, silence, speed: getSpeed,
    history: commands.history, logPosition,
    suspend(value: Suspension) {
      if (value === 'reading') player.silence()
      suspended = value
      player.wake()
    },
    destroy() { observer.disconnect(); dispose() } }
}
