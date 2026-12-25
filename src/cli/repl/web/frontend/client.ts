import { createSignal, flush, onSettled } from 'solid-js'
import { commandResult, historyPage, InvalidResponse, requestError, snapshot, type HistoryPage, type Snapshot } from './boundary.ts'

export type Direction = 'retain' | 'previous' | 'older'
export type Change = Direction | 'append' | 'reply' | 'reset'
type NoticeKind = 'error' | 'info' | 'success'
type CommandOptions = {reviewTurn?: number, hint?: string}
type Edit = {text: string}
type SubmittedEdits = {draft?: Edit, hint?: Edit}
type RetryDraft = {origin: string, edits: SubmittedEdits}
type Session = NonNullable<Snapshot['session']>
type Submission = {
  id: string
  version: string
  session: string | undefined
  input: string
  reply?: {id: string; text: string}
  edits: SubmittedEdits
  retry?: RetryDraft
}

// Two commands, edits or receipt operations can run before Solid's next
// microtask. Update the client's admission checks and edit identities
// synchronously. Solid batches the notification to their UI readers.
function createClientSlot<T>(initial: T) {
  let current = initial
  const [track, notify] = createSignal(undefined, {equals:false})
  return [
    () => { track(); return current },
    (value: T) => {
      if (value === current) return
      current = value
      notify()
    }
  ] as const
}

// The editor keeps the same edit across save changes. Re-typing the same
// words after changing them creates a new edit, protected from late receipts.
function createEditor(scope: 'session' | 'player') {
  const [entry, setEntry] = createClientSlot<Edit | undefined>(undefined)
  const stored = new Map<string, {edit: Edit; player: Session['player']}>()
  const read = () => entry()?.text ?? ''
  return {
    read,
    write(text: string) {
      if (text !== read()) setEntry(text ? {text} : undefined)
    },
    capture: (text?: string) => text === read() ? entry() : undefined,
    dirty: () => !!read().trim() || stored.size > 0,
    switchTo(previous: Session | null | undefined, next: Session | null) {
      const current = entry()
      if (previous && current?.text.trim()) stored.set(previous.id, {edit: current, player: previous.player})
      const saved = next && stored.get(next.id)
      if (next) stored.delete(next.id)
      setEntry(saved && (scope === 'session' || saved.player === next.player) ? saved.edit : undefined)
    },
    complete(edit: Edit | undefined, source?: string) {
      if (!edit) return
      if (entry() === edit) setEntry(undefined)
      else if (source && stored.get(source)?.edit === edit) stored.delete(source)
    },
    clear() {
      stored.clear()
      setEntry(undefined)
    }
  }
}

class RequestFailure extends Error {
  readonly status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

function message(error: unknown) {
  if (error instanceof DOMException && error.name === 'TimeoutError') return '主机响应超时，请检查连接后再试。'
  if (error instanceof InvalidResponse) return error.message
  if (error instanceof SyntaxError || error instanceof TypeError || error instanceof DOMException)
    return '主机返回的数据不完整，请重新连接。'
  return error instanceof Error ? error.message : '操作未完成，请稍后重试。'
}

export function createClient(publish: (data: HistoryPage | null, change: Change) => void,
                             reset: () => void, host: string) {
  const [state, setState] = createSignal<Snapshot>()
  const [online, setOnline] = createClientSlot(false)
  const [noticeText, setNotice] = createSignal('')
  const [kind, setNoticeKind] = createSignal<NoticeKind>('info')
  const [pending, setPending] = createClientSlot(false)
  const [loading, setLoading] = createClientSlot(false)
  const [historyError, setHistoryError] = createSignal('')
  const [switching, setSwitching] = createClientSlot(false)
  const [submitted, submit] = createClientSlot<Submission | undefined>(undefined)
  const draft = createEditor('session')
  const hint = createEditor('player')
  const [before, setBefore] = createSignal(0)
  const [seconds, setSeconds] = createSignal(0)
  const [cancellingId, setCancellingId] = createClientSlot<string | undefined>(undefined)
  const [downloading, setDownloading] = createClientSlot(false)
  const session = () => state()?.session
  const active = () => state()?.active
  const pendingReply = () => {
    const sent = submitted()
    return sent && sent.version === state()?.version && sent.session === session()?.id
      ? sent.reply : undefined
  }
  const cancelling = () => {
    const task = active()
    return !!task && (task.cancelling || task.id === cancellingId())
  }
  const confirming = () => !!submitted() && !active()
  const notice = () => confirming() && online() ? '正在向主机确认这次操作，请勿重复提交。' : noticeText()
  const noticeKind = () => confirming() && online() ? 'info' : kind()
  const locked = () => pending() || !!submitted() || !!active() || switching()
  const busy = () => locked() || !online()
  const connection = () => online() ? '已连接' : state() ? '已断开' : '未连接'
  const canLoad = () => online() && !!before() && !loading() && !switching()
  const hasDrafts = () => draft.dirty() || hint.dirty()
  let stream: EventSource | undefined
  let syncing: Promise<void> | undefined, queued: Promise<void> | undefined
  let started = 0, generation = 0, disconnects = 0
  let disposed = false, pairing = false, pairingError = ''
  let retryDraft: RetryDraft | undefined
  let unconfirmed: Submission | undefined
  let sendingId: string | undefined

  function warn(text: string, kind: NoticeKind = 'error') {
    setNoticeKind(kind)
    setNotice(text)
  }
  function clear() {
    generation++
    stream?.close()
    stream = undefined
    unconfirmed = retryDraft = undefined
    setState(undefined)
    submit(undefined)
    setOnline(false)
    setBefore(0)
    draft.clear()
    hint.clear()
    setHistoryError('')
    setCancellingId(undefined)
    warn('')
    flush()
    reset()
    publish(null, 'reset')
  }

  async function request(path: string, body?: object, headers: Record<string, string> = {}) {
    const epoch = generation
    let response: Response
    try {
      response = await fetch('/api/' + path, {
        cache: 'no-store', headers: body ? {'Content-Type': 'application/json'} : headers,
        method: body ? 'POST' : 'GET', body: body && JSON.stringify(body), signal: AbortSignal.timeout(15000)
      })
    } catch (e) {
      if (e instanceof DOMException && e.name === 'TimeoutError') throw e
      throw Error('连接中断，请检查网络和主机。正在重新连接…')
    }
    if (epoch !== generation) throw Error('配对已失效')
    if (!response.ok) {
      const detail = requestError(await response.json().catch(() => null))
      if (epoch !== generation) throw Error('配对已失效')
      if (response.status === 401 && state()) {
        clear()
        pairingError = '配对已失效，请打开主机终端中的新配对链接或扫描二维码。'
        warn(pairingError)
      }
      const fallback = response.status === 413 ? '输入太长，请缩短内容或分段发送。'
        : response.status === 408 ? '上传超时，请在网络恢复后重试。' : '主机未能完成请求，请稍后重试。'
      throw new RequestFailure(response.status, detail || fallback)
    }
    return response
  }

  async function history(version: string, end: number) {
    const response = await request('history', undefined, {'X-Before': String(end), 'X-Version': version})
    return historyPage(await response.json(), end)
  }
  async function earlier(direction: Direction = 'retain') {
    const previous = state()
    if (!canLoad() || !previous?.session) return false
    setLoading(true)
    setHistoryError('')
    try {
      const data = await history(previous.version, before())
      if (previous.version !== state()?.version) return false
      setBefore(data.before)
      flush()
      publish(data, direction)
      return true
    } catch (e) {
      if (previous.version === state()?.version) setHistoryError(message(e))
      if (e instanceof RequestFailure && e.status === 409) void sync()
      return false
    } finally { setLoading(false) }
  }

  // Check the actual operation, even if another tab has already changed "last".
  // Only an explicit manual resend may reuse an ID not yet seen by the host.
  function reconcile(sent: Submission, next: Snapshot) {
    if (sent !== (submitted() ?? unconfirmed)) return
    if (!next.receipt) {
      if (submitted()) warn('主机尚未确认这次操作。请核对进度，确认后可重新提交。')
      unconfirmed = next.version === sent.version ? sent : undefined
      submit(undefined)
      return
    }
    unconfirmed = undefined
    if (next.receipt.status === 'active') {
      submit(sent)
      return
    }
    submit(undefined)
    if (next.receipt.status === 'completed') {
      draft.complete(sent.edits.draft, sent.session)
      hint.complete(sent.edits.hint, sent.session)
      if (sent.retry && sent.retry.origin === next.receipt.retryOf) {
        draft.complete(sent.retry.edits.draft, sent.session)
        hint.complete(sent.retry.edits.hint, sent.session)
      }
    } else if (next.retry?.origin === sent.id) {
      retryDraft = {origin: sent.id, edits: sent.edits}
    }
  }

  function subscribe() {
    if (disposed || (stream && stream.readyState !== EventSource.CLOSED)) return
    const events = stream = new EventSource('/api/events')
    // Subscribe before checking again, including after each SSE reconnection.
    events.onopen = events.onmessage = () => { if (events === stream) void sync() }
    events.onerror = () => {
      if (events === stream && events.readyState !== EventSource.CLOSED) void sync()
    }
  }

  // The published state, current draft and matching history change together.
  async function refresh() {
    const epoch = generation, network = disconnects
    const check = submitted() ?? unconfirmed
    try {
      const response = await request('state', undefined, check ? {'X-Request': check.id} : undefined)
      if (epoch !== generation || network !== disconnects) return
      const instance = response.headers.get('X-NEKOS-Host')
      if (!instance) throw new InvalidResponse('主机缺少作品标识，请核对版本。')
      if (instance !== host) {
        // A different tab can pair with a restarted service at the same URL.
        // Drop the old session before any history is decoded against its cast.
        clear()
        location.reload()
        return
      }
      const next = snapshot(await response.json(), check?.id)
      if (epoch !== generation || network !== disconnects) return
      const previous = state()
      const s = next.session
      const switched = previous?.session?.id !== s?.id
      let data: HistoryPage | undefined
      if (s && (switched || previous?.session?.count !== s.count)) {
        setSwitching(true)
        data = await history(next.version, s.count)
      }
      if (epoch !== generation || network !== disconnects) return
      pairingError = ''
      if (!online() || previous?.version !== next.version) {
        setHistoryError('')
        warn('')
      }
      setOnline(true)
      if (next.active) {
        started = Date.now() - next.active.seconds * 1000
        setSeconds(next.active.seconds)
      }
      if (cancellingId() !== next.active?.id) setCancellingId(undefined)
      if (retryDraft?.origin !== next.retry?.origin) retryDraft = undefined
      // SSE may publish the turn before the command returns. Only a matching
      // operation can move a reader from an older turn to their own reply.
      const local = next.last.status === 'completed' &&
        (next.last.id === sendingId || next.last.id === submitted()?.id || next.last.id === unconfirmed?.id)
      if (check) reconcile(check, next)
      if (previous?.version !== next.version) {
        if (switched) {
          draft.switchTo(previous?.session, s)
          hint.switchTo(previous?.session, s)
        } else if (previous?.session?.player !== s?.player) {
          hint.write('')
        }
        const {notice, status} = next.last
        if (notice) warn(notice, status === 'completed' ? 'success' : status === 'cancelled' ? 'info' : 'error')
      }
      setState(next)
      const append = !switched && s && previous?.session && previous.session.count + 1 === s.count
      if (data && !append) setBefore(data.before)
      else if (!s) setBefore(0)
      // The imperative reader reads the new session and pagination cursor.
      if (data || (!s && previous?.version !== next.version)) {
        flush()
        const reply = local && data?.turns.at(-1)?.input.trim()
        publish(data ?? null, !append ? 'reset' : reply ? 'reply' : 'append')
      }
      subscribe()
    } catch (e) {
      if (epoch !== generation) return
      setOnline(false)
      if (e instanceof RequestFailure && e.status === 401) {
        warn(pairingError || e.message, pairingError ? 'error' : 'info')
      } else {
        warn(message(e) + (submitted() || active() ? ' 主机可能仍在执行，请等待同步。' : ''))
      }
    } finally { setSwitching(false) }
  }

  function sync(): Promise<void> {
    // A queued refresh or an already dispatched SSE event can outlive its owner.
    if (disposed) return Promise.resolve()
    // Coalesce invalidations, but do not make a caller wait on future polls.
    if (!syncing) {
      syncing = refresh().finally(() => { syncing = undefined })
      return syncing
    }
    queued ??= syncing.then(() => {
      queued = undefined
      return sync()
    })
    return queued
  }
  async function connect() {
    const token = location.hash.slice(1)
    if (token) {
      window.history.replaceState(null, '', '/')
      pairing = true
      pairingError = ''
      if (!state()) warn('正在配对…', 'info')
      try { await request('pair', {token}) }
      catch (e) {
        pairingError = e instanceof RequestFailure ? e.message
          : '未能完成配对。请检查连接，再打开主机终端中的完整配对链接。'
      }
      finally { pairing = false }
    }
    await sync()
  }
  onSettled(() => {
    if (typeof window === 'undefined') return
    const controller = new AbortController()
    const { signal } = controller
    const poll = setInterval(() => {
      if (!pairing && (!online() || submitted() || active() || stream?.readyState !== EventSource.OPEN)) void sync()
    }, 5000)
    const timer = setInterval(() => {
      if (active()) setSeconds(Math.floor((Date.now() - started) / 1000))
    }, 1000)
    window.addEventListener('hashchange', () => void connect(), {signal})
    window.addEventListener('online', () => void sync(), {signal})
    window.addEventListener('offline', () => {
      // A response already in flight must not undo the disconnect notification.
      disconnects++
      setOnline(false)
      warn(active() || submitted() ? '连接中断，主机可能仍在执行，恢复连接后将核对进度。' : '连接中断，网络恢复后将自动重连。')
    }, {signal})
    document.addEventListener('visibilitychange', () => { if (!document.hidden) void sync() }, {signal})
    window.addEventListener('pageshow', e => { if (e.persisted) void sync() }, {signal})
    void connect()
    return () => {
      disposed = true
      generation++
      stream?.close()
      stream = undefined
      controller.abort()
      clearInterval(timer)
      clearInterval(poll)
    }
  })

  function list(target: 'session' | 'scene') {
    return command(':' + target + ' list', 'list', false)
  }
  function execute(input: string, debug = false, fromDraft = false, options?: CommandOptions) {
    return command(input, debug ? 'debug' : 'command', fromDraft, options)
  }
  async function command(input: string, route: 'command' | 'debug' | 'list', fromDraft: boolean, options?: CommandOptions) {
    const epoch = generation
    const version = state()!.version
    const id = route === 'command' && unconfirmed?.input === input && unconfirmed.version === version
      ? unconfirmed.id : crypto.randomUUID()
    const edits = {
      draft: fromDraft ? draft.capture(input) : undefined,
      hint: hint.capture(options?.hint)
    }
    // A state update can arrive before the acceptance response. Keep the
    // candidate edit until the host confirms which operation was retried.
    const sent: Submission = {id, version, input, session: session()?.id, edits, retry: retryDraft}
    if (route === 'command') sendingId = id
    try {
      const response = await request(route === 'debug' ? 'debug' : 'command', {
        input, version, id, reviewTurn: options?.reviewTurn
      })
      const result = commandResult(await response.json(), id)
      if (epoch !== generation) throw Error('配对已失效')
      if (result.accepted) {
        if (result.playerInput) sent.reply = {id, text: result.playerInput}
        submit(sent)
      }
      else if (state()?.version !== version) throw new RequestFailure(409, '存档状态已改变，请重新打开。')
      return result
    } catch (e) {
      if (epoch === generation && route === 'command' && !(e instanceof RequestFailure && e.status < 500)) {
        submit(sent)
      }
      throw e
    } finally { if (sendingId === id) sendingId = undefined }
  }
  async function perform(action: () => Promise<void>) {
    if (busy()) return
    const epoch = generation
    setPending(true)
    warn('')
    try { await action() }
    catch (e) {
      if (epoch === generation) {
        if (!submitted()) warn(message(e))
        await sync()
      }
    } finally { setPending(false) }
  }
  async function cancel() {
    const task = active()
    if (!task?.cancel || cancelling() || !online()) return
    setCancellingId(task.id)
    try { await request('cancel', {id: task.id}) }
    catch (e) {
      if (active()?.id === task.id) {
        setCancellingId(undefined)
        warn(message(e))
      }
    }
    await sync()
  }
  async function logout() {
    try {
      await request('logout', {})
      clear()
      await sync()
    } catch (e) { if (state()) warn(message(e)) }
  }
  async function download() {
    const current = state()
    if (!current?.session || downloading() || !online()) return
    setDownloading(true)
    try {
      const response = await request('export', undefined, {'X-Version': current.version})
      const file = await response.blob()
      if (state()?.version !== current.version) { warn('存档已变化，请核对后重新下载。'); return }
      const link = document.createElement('a')
      link.href = URL.createObjectURL(file)
      link.download = 'NEKOS-' + current.session.id + '.md'
      link.click()
      setTimeout(() => URL.revokeObjectURL(link.href), 30000)
    } catch (e) {
      if (state()) warn(message(e))
      if (e instanceof RequestFailure && e.status === 409) void sync()
    } finally { setDownloading(false) }
  }
  return { state, session, active, online, locked, busy, connection, seconds, pendingReply,
    draft: draft.read, setDraft: draft.write, hint: hint.read, setHint: hint.write,
    notice, warn, canLoad, before, earlier, sync, execute, list, perform, cancel, logout, download,
    noticeKind, loading, historyError, confirming, cancelling, downloading, hasDrafts, reconnect: sync }
}
