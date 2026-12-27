import { createEffect, createMemo, createSignal, createStore, flush, For, onFlush, onSettled, Show } from 'solid-js'
import type { HistoryPage } from './boundary.ts'
import type { Change, createClient, Direction } from './client.ts'
import type { Bookmark } from './adv/playback.ts'
import type { Suspension } from './adv/view.tsx'
import { createIdleSession, type IdleSession } from './adv/idle.ts'
import { idleBottom, portraits } from './adv/portraits.ts'
import { createImagePool, type ImagePool } from './adv/images.ts'
import { pageId, paragraphs } from './adv/paragraphs.ts'
import { formatTime, lineParts, playerAction } from './format.ts'
import { Button } from './ui/Button.tsx'
import historyStyles from './adv/History.module.css'
import { readPreference, writePreference } from './preferences.ts'
import { positionText, textPosition, type Destination, type TextPosition } from './reading-position.ts'

type Module = typeof import('./adv/replay.ts')
type Client = ReturnType<typeof createClient>
type Start = Parameters<Module['mountReplay']>[3]

function Transcript(props: {turn: number, body: string, input?: string}) {
  return <>
    <Show when={props.input}>{input =>
      <div class="input" aria-label="你的输入">
        <For each={paragraphs(input())}>{(line, i) => {
          const id = () => pageId(props.turn, 'input', i())
          const action = playerAction(line)
          return <p id={'story-' + id()} data-story-page={id()}>
            <Show when={action !== null} fallback={line}>
              <span class="action-label">你的动作</span><span class="player-action">{action}</span>
            </Show>
          </p>
        }}</For>
      </div>
    }</Show>
    <For each={paragraphs(props.body)}>{(line, i) => {
      const id = () => pageId(props.turn, 'body', i())
      const {time, narration, speaker, action, text} = lineParts(line)
      return <p id={'story-' + id()} data-story-page={id()} class={{narration, 'story-time': !!time}}>
        <Show when={speaker}><strong class="speaker">{speaker}：</strong></Show>
        <Show when={action}><em class="action">（{action}）</em></Show>
        {time ? <time datetime={time} title={time}>{text}</time> : text}
      </p>
    }}</For>
  </>
}

function Empty() {
  return <>
    <h3>写下第一句</h3>
    <p>输入台词或动作开始故事，也可以点<span>「旁观一轮」</span>，看看接下来会发生什么。</p>
  </>
}

export function createReader(client: Client, focusDraft: () => void, openSaves: (turn?: number) => void,
  openIdeas: () => void) {
  const emptyHistory = (): HistoryPage => ({before: 0, opening: null, openingTime: null, openingBackground: null, turns: [], assets: {backgrounds: [], portraits: false}})
  const [history, setHistory] = createStore<HistoryPage>(emptyHistory())
  const [active, setActive] = createSignal(false)
  const [ready, setReady] = createSignal(false)
  const [writing, setWriting] = createSignal(false)
  // An explicit history jump dismisses the preview for this submission.
  // Progress updates within the same request must not reopen it.
  const [dismissedReply, dismissReply] = createSignal<string>()
  const pendingReply = createMemo(() => {
    const reply = client.pendingReply()
    return reply && reply.id !== dismissedReply() ? reply.text : undefined
  })
  const [advTurn, setAdvTurn] = createSignal<number>()
  const [showJump, setShowJump] = createSignal(false)
  const [unread, setUnread] = createSignal(0)
  const portrait = matchMedia('(orientation: portrait)')
  const reduced = matchMedia('(prefers-reduced-motion: reduce)')
  let models: IdleSession | undefined
  let images: ImagePool | undefined
  let story!: HTMLElement, pages!: HTMLElement, root!: HTMLDivElement
  let prefer = readPreference('reader-mode') === 'adv'
  let reader: Module | undefined
  let adv: ReturnType<Module['mountReplay']> = null
  let bookmark: { session: string; page: Bookmark } | undefined
  let position: TextPosition | undefined
  let panelPause: Suspension = null, disposed = false, retryEarlier = false

  const newest = () => history.turns.at(-1)?.turn ?? 0
  // The response boundary checks that this window is contiguous.
  const turnTime = (turn: number) => turn === 0 ? history.openingTime : history.turns[turn - history.before - 1]?.time
  // The text scroll anchor only restores reading position. A fork target comes
  // from an explicit turn action, never the first visible paragraph.
  const viewTurn = () => active() ? advTurn() : undefined

  function rememberText() {
    position = textPosition(story)
    const behind = !!position && !position.end && position.turn < newest()
    setShowJump(behind && story.scrollHeight - story.clientHeight - story.scrollTop > 80)
    if (!behind) setUnread(0)
  }
  function moveText(destination: Destination) {
    // Reflowing a previously unscrolled story starts at the latest heading.
    const fit = 'end' in destination && destination.end && !destination.scroll
    positionText(story, fit ? {turn: newest()} : destination)
    rememberText()
  }
  function onScroll() {
    if (active() || story.scrollTop === position?.scroll) return
    rememberText()
    retryEarlier = story.scrollTop <= 80 && !!client.before() && !client.online()
    if (story.scrollTop <= 80 && client.canLoad() && !client.historyError()) void client.earlier()
  }

  // A reconnect does not itself dispatch a scroll event at the top of the list.
  createEffect(client.canLoad, available => {
    if (!available || !retryEarlier) return
    onFlush(() => {
      if (disposed || !retryEarlier || active() || !client.canLoad()) return
      retryEarlier = false
      if (story.scrollTop <= 80) void client.earlier()
    })
  })

  // A modal may close and dismiss the editor in the same event. Apply
  // the committed writing state before a new turn decides whether to follow.
  function syncPause(editing: boolean) {
    adv?.suspend(panelPause ?? (editing ? 'reading' : null))
  }
  createEffect(writing, syncPause)

  // Image status can change without a new story version. A session change
  // replaces the reader and invalidates this callback.
  createEffect(client.state, state => {
    const mounted = adv
    if (mounted && state?.session) queueMicrotask(() => {
      if (!disposed && mounted === adv && client.state() === state) mounted.syncBackgrounds(state)
    })
  })

  function releaseAssets() {
    models?.destroy()
    models = undefined
    images?.destroy()
    images = undefined
  }

  function preloadModels() {
    models?.preload(portraits.actors.keys())
  }

  onSettled(() => {
    // The rotate screen is inside the stage. Leave edit mode so its text-mode
    // action is reachable after turning a device with the keyboard open.
    const rotate = () => { if (portrait.matches && writing()) resume() }
    const motion = () => { if (!reduced.matches) preloadModels() }
    portrait.addEventListener('change', rotate)
    reduced.addEventListener('change', motion)
    const observer = new ResizeObserver(() => {
      if (active() || !position) return
      if (!position.scroll && client.historyError()) rememberText()
      else moveText(position)
    })
    observer.observe(story)
    observer.observe(pages)
    if (prefer) void enable()
    return () => {
      disposed = true
      portrait.removeEventListener('change', rotate)
      reduced.removeEventListener('change', motion)
      observer.disconnect()
      adv?.destroy()
      releaseAssets()
      document.body.classList.remove('reading-adv')
    }
  })

  function compose() {
    if (client.locked()) return
    if (adv && portrait.matches) toggle()
    if (adv) {
      adv.silence()
      setWriting(true)
      flush() // The draft must be visible before focusing it.
    }
    focusDraft()
  }
  function resume() {
    if (!adv) return
    setWriting(false)
    if (!panelPause) root.focus({preventScroll: true})
  }
  function stop() {
    setWriting(false)
    adv?.destroy()
    adv = null
    setReady(false)
  }
  function latest() {
    if (adv) adv.latest()
    else moveText({turn: newest()})
  }
  function showText() {
    stop()
    document.body.classList.remove('reading-adv')
    setActive(false)
    flush() // Restore the scroll anchor against visible, up-to-date text.
    moveText(position ?? {turn: newest()})
  }

  let beforePage: string | undefined
  function earlier(direction: Direction) {
    if (!client.canLoad()) return
    beforePage = adv?.current()
    void client.earlier(direction).then(loaded => {
      if (!loaded && direction === 'previous' && active() && client.historyError()) {
        client.warn(client.historyError())
      }
    })
  }

  function mount(start: Start, initialReply = false) {
    const session = client.session()
    if (!prefer || !reader || !session) return
    const editing = writing() && !!start.bookmark
    stop()
    retryEarlier = false
    document.body.classList.add('reading-adv')
    setActive(true)
    setAdvTurn(undefined)
    setReady(true)
    flush() // Commit the history window and reveal the host before reading its asset list.
    images ??= createImagePool(matchMedia('(pointer: coarse) and (hover: none)').matches, history.assets)
    images.select(session.id)
    if (idleBottom && history.assets.portraits) {
      models ??= createIdleSession(idleBottom, () => reduced.matches, undefined, images.mobile)
      preloadModels()
    }
    try {
      adv = reader.mountReplay(root, history, session.scene || '自由故事', start, {
        onEnd: compose, initialReply, idleSession: models, images: {pool: images, state: client.state()!},
        interaction: {
          locked: client.locked, loading: client.loading, pendingReply,
          historyActions: Navigation, turnTime,
          onTurn: setAdvTurn, onText: toggle, onFork: openSaves,
          onRead: () => {
            const reply = client.pendingReply()
            if (reply) dismissReply(reply.id)
            resume()
          },
          onIdeas: openIdeas,
          onHistoryClose: () => { if (writing() && !panelPause) focusDraft() },
        },
        onEarlier: client.before() ? () => earlier('previous') : undefined
      })
      setReady(!!adv)
      images.preload()
      if (editing && adv) setWriting(true)
      syncPause(editing)
      if (adv && !panelPause && !editing && !start.log) root.focus({preventScroll: true})
    } catch {
      prefer = false
      client.warn('ADV 阅读加载失败，已切回文字阅读。')
      showText()
    }
  }

  async function enable() {
    try { reader ??= await import('./adv/replay.ts') }
    catch {
      prefer = false
      client.warn('暂时无法打开 ADV，请稍后再试。')
      return
    }
    if (!prefer || disposed || !client.session() || active()) return
    rememberText()
    mount({bookmark:bookmark?.page, previous: false})
    bookmark = undefined
  }
  function toggle() {
    prefer = !prefer
    writePreference('reader-mode', prefer ? 'adv' : 'text')
    if (prefer) void enable()
    else {
      const session = client.session()
      bookmark = adv && session ? {session:session.id, page:adv.bookmark()} : undefined
      showText()
    }
  }

  function publish(data: HistoryPage | null, change: Change) {
    if (!data) releaseAssets()
    else images?.select(client.session()?.id)
    if (change === 'reset' || !data) {
      // Reconnecting may replace the history window without changing saves.
      if (!data || bookmark?.session !== client.session()?.id) bookmark = undefined
      position = undefined
      retryEarlier = false
      setShowJump(false)
      setUnread(0)
      setWriting(false)
      setHistory(() => data ?? emptyHistory())
      if (data && prefer && reader) {
        mount({bookmark:bookmark?.page, previous: false})
        bookmark = undefined
      }
      else showText()
      return
    }

    if (change === 'append' || change === 'reply') {
      if (writing()) resume()
      const row = data.turns.at(-1)!
      setHistory(draft => { draft.turns.push(row) })
      flush() // Both the playback clock and text scroll measurements use this turn.
      // Replies sent here follow the player's own input. Other tabs and
      // text-only navigation leave the saved ADV position alone.
      if (change === 'reply') bookmark = undefined
      if (position?.end) position = undefined
      if (reader && adv) {
        const retain = change === 'reply' && dismissedReply() === client.state()?.last.id
        // Appending can display the new background synchronously.
        adv.syncBackgrounds(client.state()!)
        try { adv.append(reader.replayPages({turns: [row]}), retain ? 'retain' : change) }
        catch { mount({previous: false}, change === 'reply') }
      } else if (active()) mount({previous: false}, change === 'reply')
      else if (!position) latest()
      else {
        setUnread(count => count + 1)
        moveText(position)
      }
      return
    }

    // Older pages are prepended. Keep the current page or scroll anchor, even if
    // the user changed modes or continued reading while waiting for the request.
    const current = adv?.bookmark()
    const {turns, ...metadata} = data
    setHistory(draft => {
      Object.assign(draft, metadata)
      draft.turns.unshift(...turns)
    })
    if (active()) {
      mount({
        bookmark: current, previous: change === 'previous' && current?.id === beforePage,
        log: adv?.logPosition(),
      })
    } else if (position) {
      flush()
      moveText(position)
    }
  }

  function Mode() {
    return <button id="mode" onClick={toggle} disabled={!client.session()}
      title={active() ? '切换到文字阅读' : '切换到 ADV 横屏逐段阅读'}
      aria-label={active() ? '切换到文字阅读' : '切换到 ADV 横屏逐段阅读'}>{active() ? '文字' : 'ADV'}</button>
  }

  function Jump() {
    const label = () => unread() ? `有 ${unread()} 个新回合，回到最新` : '回到最新'
    return <span class="story-jump" aria-live="polite">
      <Show when={!active() && (showJump() || unread())}>
        <button id="story-latest" aria-label={label()} title={label()} onClick={latest}>
          {unread() ? `新回合 ${unread()}` : '回到最新'}
        </button>
      </Show>
    </span>
  }

  function earlierLabel() {
    if (!client.before()) return '已到开场'
    if (!client.online()) return '等待连接'
    if (client.loading()) return '加载中…'
    return client.historyError() ? '重新加载' : '更早回合'
  }
  function Navigation(props: {close: () => void}) {
    return <nav class={historyStyles.navigation} aria-label="回合导航">
      <Button id="adv-earlier" variant="quiet" size="sm" disabled={!client.canLoad()}
        title={client.historyError() || undefined} onClick={() => earlier('older')}>{earlierLabel()}</Button>
      <Button id="adv-latest" variant="outline" size="sm" onClick={() => { props.close(); latest() }}>最新回合</Button>
    </nav>
  }
  function Heading(props: {turn: number, time?: string}) {
    const title = () => props.turn ? '第 ' + props.turn + ' 回合' : '开场'
    return <h3 class="turn-meta" aria-label={title()}>
      <span>{title()}</span>
      <Show when={props.time}>{value =>
        <time datetime={value()} title={value()}>{formatTime(value())}</time>
      }</Show>
      <button class="story-fork" aria-label={'从' + title() + '分叉'}
        disabled={client.busy()} onClick={() => openSaves(props.turn)}>从此分叉</button>
    </h3>
  }
  function Readers() {
    return <>
      <main id="story" ref={story} hidden={active()} onScroll={onScroll} aria-label="故事正文" tabindex="0">
        <article id="pages" ref={pages}>
          <Show when={!client.session()}>
            <div class="intro"><img src="/192.png" alt=""/><h3>NEKOS</h3>
              <p role="status">{client.state() ? '从一段新的故事开始，或接着上次阅读。' : client.notice() || '正在连接…'}</p>
              <Show when={client.state()}><Button variant="primary" onClick={() => openSaves()}>选择场景或存档</Button></Show>
              <Show when={!client.state() && client.notice()}>
                <Button id="story-connect" onClick={() => void client.reconnect()}>重新连接</Button>
              </Show>
            </div>
          </Show>
          <Show when={client.session() && !history.opening && !history.turns.length}>
            <div class="story-empty"><Empty/></div>
          </Show>
          <Show when={history.turns.length && !history.opening}>
            <div class="story-history">
              <Show when={client.before()} fallback={<small>已到开场</small>}>
                <Show when={client.historyError()}><small role="alert">{client.historyError()}</small></Show>
                <Button id="story-earlier" aria-live="polite" disabled={!client.canLoad()} onClick={() => earlier('retain')}>{earlierLabel()}</Button>
              </Show>
            </div>
          </Show>
          <Show when={history.opening} keyed>{opening =>
            <section class="story-turn opening" data-turn="0" id="turn-0">
              <Heading turn={0}/>
              <Transcript turn={0} body={opening}/>
            </section>
          }</Show>
          <For each={history.turns}>{row =>
            <section class="story-turn" data-turn={row.turn} id={'turn-' + row.turn}>
              <Heading turn={row.turn} time={row.time}/>
              <Transcript turn={row.turn} input={row.input} body={row.body}/>
            </section>
          }</For>
        </article>
      </main>
      <div id="adv" ref={root} hidden={!ready()} class={{'adv-writing': writing()}}/>
      <div id="adv-empty" class="story-empty" hidden={!active() || ready()}>
        <Show when={active() && !ready() && pendingReply()} fallback={<Empty/>}>
          {text => <div data-pending-reply="" role="status"><h3>你的回复</h3><p>{text()}</p></div>}
        </Show>
      </div>
    </>
  }

  return { Mode, Jump, Readers, publish, compose, resume, active, ready, writing, viewTurn,
    history: () => adv?.history(),
    setPanelPause(value: Suspension) { panelPause = value; syncPause(writing()) } }
}
