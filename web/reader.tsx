import { createEffect, createMemo, createSignal, createStore, flush, onFlush, onSettled, Show } from 'solid-js'
import type { HistoryPage } from './protocol/boundary.ts'
import type { Change, createClient, Direction } from './client.ts'
import type { Bookmark } from './adv/playback.ts'
import type { AdvAssets } from './adv/replay.ts'
import type { Suspension } from './adv/view.tsx'
import { readPreference, writePreference } from './display.ts'
import { positionText, textPosition, type Destination, type TextPosition } from './reading-position.ts'
import { Empty, Jump, TextReader } from './transcript.tsx'

type Module = typeof import('./adv/replay.ts')
type Client = ReturnType<typeof createClient>
type Start = Parameters<Module['mountReplay']>[3]

export function createReader(client: Client, focusDraft: () => void, openSaves: (turn?: number) => void,
  openIdeas: () => void) {
  const emptyHistory = (): HistoryPage => ({ before: 0, opening: null, openingTime: null, openingBackground: null, turns: [], assets: { backgrounds: [], portraits: false } })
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
  const [stageHidden, setStageHidden] = createSignal(false)
  const [showJump, setShowJump] = createSignal(false)
  const [unread, setUnread] = createSignal(0)
  const hasJump = () => !active() && (showJump() || !!unread())
  const portrait = matchMedia('(orientation: portrait)')
  const reduced = matchMedia('(prefers-reduced-motion: reduce)')
  let assets: AdvAssets | undefined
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
    positionText(story, fit ? { turn: newest() } : destination)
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
    assets?.destroy()
    assets = undefined
  }

  onSettled(() => {
    // The rotate screen is inside the stage. Leave edit mode so its text-mode
    // action is reachable after turning a device with the keyboard open.
    const rotate = () => { if (portrait.matches && writing()) resume() }
    const motion = () => { if (!reduced.matches) assets?.preloadModels() }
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
    if (!panelPause) root.focus({ preventScroll: true })
  }
  function stop() {
    setWriting(false)
    setStageHidden(false)
    adv?.destroy()
    adv = null
    setReady(false)
  }
  function latest() {
    if (adv) adv.latest()
    else moveText({ turn: newest() })
  }
  function showText() {
    stop()
    setActive(false)
    flush() // Restore the scroll anchor against visible, up-to-date text.
    moveText(position ?? { turn: newest() })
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

  function earlierLabel() {
    if (!client.before()) return '已到开场'
    if (!client.online()) return '等待连接'
    if (client.loading()) return '加载中…'
    return client.historyError() ? '重新加载' : '更早回合'
  }
  function Navigation(props: { close: () => void }) {
    const HistoryNav = reader!.HistoryNavigation
    return <HistoryNav
      canLoad={client.canLoad()}
      earlierLabel={earlierLabel()}
      error={client.historyError() || undefined}
      onEarlier={() => earlier('older')}
      onLatest={() => { props.close(); latest() }}
    />
  }

  function mount(start: Start, initialReply = false) {
    const session = client.session()
    if (!prefer || !reader || !session) return
    const editing = writing() && !!start.bookmark
    stop()
    retryEarlier = false
    setActive(true)
    setAdvTurn(undefined)
    setReady(true)
    flush() // Commit the history window and reveal the host before reading its asset list.
    assets ??= reader.createAdvAssets(() => reduced.matches)
    const { images, models } = assets.prepare(session.id, history.assets)
    try {
      adv = reader.mountReplay(root, history, session.scene || '自由故事', start, {
        onEnd: compose, initialReply, idleSession: models, images: { pool: images, state: client.state()! },
        interaction: {
          locked: client.locked, loading: client.loading, pendingReply,
          historyActions: Navigation, turnTime,
          onTurn: setAdvTurn, onHidden: setStageHidden, onText: toggle, onFork: openSaves,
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
      assets.preloadImages()
      if (editing && adv) setWriting(true)
      syncPause(editing)
      if (adv && !panelPause && !editing && !start.log) root.focus({ preventScroll: true })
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
    mount({ bookmark: bookmark?.page, previous: false })
    bookmark = undefined
  }
  function toggle() {
    prefer = !prefer
    writePreference('reader-mode', prefer ? 'adv' : 'text')
    if (prefer) void enable()
    else {
      const session = client.session()
      bookmark = adv && session ? { session: session.id, page: adv.bookmark() } : undefined
      showText()
    }
  }

  function publish(data: HistoryPage | null, change: Change) {
    if (!data) releaseAssets()
    else assets?.select(client.session()?.id)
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
        mount({ bookmark: bookmark?.page, previous: false })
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
        try { adv.append(reader.replayPages({ turns: [row] }), retain ? 'retain' : change) }
        catch { mount({ previous: false }, change === 'reply') }
      } else if (active()) mount({ previous: false }, change === 'reply')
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
    const { turns, ...metadata } = data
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

  function ReaderJump() {
    return <Jump visible={hasJump()} unread={unread()} onLatest={latest}/>
  }

  function Readers() {
    return <>
      <TextReader
        storyRef={el => { story = el }}
        pagesRef={el => { pages = el }}
        hidden={active()}
        onScroll={onScroll}
        hasSession={!!client.session()}
        hasState={!!client.state()}
        notice={client.notice()}
        history={history}
        before={client.before()}
        historyError={client.historyError()}
        canLoad={client.canLoad()}
        earlierLabel={earlierLabel()}
        busy={client.busy()}
        onOpenSaves={openSaves}
        onReconnect={() => void client.reconnect()}
        onEarlier={() => earlier('retain')}
      />
      <div id="adv" ref={root} hidden={!ready()} class={{ 'adv-writing': writing() }}/>
      <div id="adv-empty" class="story-empty" hidden={!active() || ready()}>
        <Show when={active() && !ready() && pendingReply()} fallback={<Empty/>}>
          {text => <div data-pending-reply="" role="status"><h3>你的回复</h3><p>{text()}</p></div>}
        </Show>
      </div>
    </>
  }

  return {
    Mode, Jump: ReaderJump, Readers, publish, compose, resume, active, ready, writing, viewTurn,
    hasJump, stageHidden,
    focus: () => { if (adv) root.focus({ preventScroll: true }) },
    history: () => adv?.history(),
    setPanelPause(value: Suspension) { panelPause = value; syncPause(writing()) }
  }
}
