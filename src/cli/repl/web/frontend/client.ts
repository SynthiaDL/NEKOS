import { batch, createSignal, onCleanup, onMount } from 'solid-js'
import { commandResult, historyPage, snapshot, type HistoryPage, type Snapshot } from './boundary.ts'

export type Direction = 'retain' | 'previous' | 'older'
export type Change = Direction | 'append' | 'reset'

export function createClient(publish: (data: HistoryPage | null, change: Change) => void,
                             reset: () => void) {
  const [state, setState] = createSignal<Snapshot>()
  const [online, setOnline] = createSignal(false)
  const [notice, warn] = createSignal('')
  const [pending, setPending] = createSignal(false)
  const [loading, setLoading] = createSignal(false)
  const [switching, setSwitching] = createSignal(false)
  const [submitted, submit] = createSignal<{id: string, version: string}>()
  const [draft, setDraft] = createSignal('')
  const [before, setBefore] = createSignal(0)
  const [seconds, setSeconds] = createSignal(0)
  const session = () => state()?.session
  const active = () => state()?.active
  const locked = () => pending() || !!submitted() || !!active() || switching()
  const busy = () => locked() || !online()
  const connection = () => online() ? '已连接' : state() ? '已断开' : '未连接'
  const canLoad = () => online() && !!before() && !loading() && !switching()
  const drafts = new Map<string | undefined, string>()
  let stream: EventSource | undefined
  let syncing = false, again = false, started = 0, generation = 0

  function clear() {
    generation++
    stream?.close()
    stream = undefined
    drafts.clear()
    batch(() => {
      setState(undefined)
      submit(undefined)
      setOnline(false)
      setBefore(0)
      setDraft('')
      warn('')
      reset()
      publish(null, 'reset')
    })
  }

  async function request(path: string, body?: object, headers: Record<string, string> = {}) {
    const epoch = generation
    const response = await fetch('/api/' + path, {
      cache: 'no-store', headers: body ? {'Content-Type': 'application/json'} : headers,
      method: body ? 'POST' : 'GET', body: body && JSON.stringify(body), signal: AbortSignal.timeout(15000)
    })
    if (epoch !== generation) throw Error('配对已失效')
    if (response.status === 401) clear()
    if (response.status === 409) void sync()
    if (!response.ok) {
      const data = await response.json().catch(() => null)
      throw Error(data?.error ?? '请求失败 ' + response.status)
    }
    return response
  }

  async function history(version: string, end: number) {
    const response = await request('history', undefined, {'X-Before': String(end), 'X-Version': version})
    return historyPage(await response.json(), end)
  }
  async function earlier(direction: Direction = 'retain') {
    const previous = state()
    if (!canLoad() || syncing || !previous?.session) return
    setLoading(true)
    try {
      const data = await history(previous.version, before())
      if (previous.version === state()?.version) {
        setBefore(data.before)
        publish(data, direction)
      }
    } catch (e) { warn(message(e)) }
    finally { setLoading(false) }
  }

  // SSE only signals invalidation. Fetch a complete snapshot and its matching
  // history window before changing the visible session or its draft.
  async function sync(fallback = '') {
    if (syncing) { again = true; return }
    syncing = true
    const epoch = generation
    try {
      const next = snapshot(await (await request('state')).json())
      const previous = state()
      const s = next.session
      const switched = previous?.session?.id !== s?.id
      let data: HistoryPage | undefined
      if (s && (switched || previous?.session?.count !== s.count)) {
        setSwitching(true)
        data = await history(next.version, s.count)
      }
      if (epoch !== generation) return
      batch(() => {
        const sent = submitted()
        if (sent && sent.version !== next.version) {
          if (next.last.id === sent.id && next.last.status === 'completed') setDraft('')
          submit(undefined)
        }
        if (!online()) warn('')
        setOnline(true)
        if (next.active) {
          started = Date.now() - next.active.seconds * 1000
          setSeconds(next.active.seconds)
        }
        if (previous?.version !== next.version) {
          if (switched) {
            if (previous) drafts.set(previous.session?.id, draft())
            setDraft(drafts.get(s?.id) ?? '')
          }
          warn(next.last.notice ?? '')
        }
        setState(next)
      })
      if (data && s) {
        const append = !switched && previous?.session && previous.session.count + 1 === s.count
        if (!append) setBefore(data.before)
        publish(data, append ? 'append' : 'reset')
      } else if (!s && previous?.version !== next.version) {
        setBefore(0)
        publish(null, 'reset')
      }
      if (!stream || stream.readyState === EventSource.CLOSED) {
        stream = new EventSource('/api/events')
        stream.onmessage = () => void sync()
        stream.onerror = () => { setOnline(false); void sync() }
      }
    } catch (e) {
      setOnline(false)
      warn(state() ? '连接中断，正在重新连接…' : fallback || message(e))
    } finally {
      setSwitching(false)
      syncing = false
      if (again) { again = false; void sync() }
    }
  }

  async function connect() {
    const token = location.hash.slice(1)
    window.history.replaceState(null, '', '/')
    let error = ''
    if (token) {
      try { await request('pair', {token}) } catch (e) { error = message(e) }
    }
    await sync(error)
  }
  onMount(() => {
    const controller = new AbortController()
    const { signal } = controller
    const poll = setInterval(() => {
      if (!online() || submitted() || active() || stream?.readyState !== EventSource.OPEN) void sync()
    }, 5000)
    const timer = setInterval(() => {
      if (active()) setSeconds(Math.floor((Date.now() - started) / 1000))
    }, 1000)
    window.addEventListener('online', () => void sync(), {signal})
    window.addEventListener('offline', () => setOnline(false), {signal})
    document.addEventListener('visibilitychange', () => { if (!document.hidden) void sync() }, {signal})
    window.addEventListener('pageshow', e => { if (e.persisted) void sync() }, {signal})
    onCleanup(() => {
      generation++
      stream?.close()
      controller.abort()
      clearInterval(timer)
      clearInterval(poll)
    })
    void connect()
  })

  async function execute(input: string, debug = false, fromDraft = false) {
    const version = state()!.version
    const id = crypto.randomUUID()
    if (fromDraft) submit({id, version})
    try {
      const response = await request(debug ? 'debug' : 'command', {input, version, id})
      const result = commandResult(await response.json())
      if (!result.accepted && fromDraft) submit(undefined)
      return result
    } catch (e) {
      if (fromDraft) submit(undefined)
      throw e
    }
  }
  async function perform(action: () => Promise<void>) {
    if (busy()) return
    setPending(true)
    warn('')
    try { await action() }
    catch (e) { warn(message(e)); void sync() }
    finally { setPending(false) }
  }
  async function cancel() {
    const task = active()
    if (!task?.cancel) return
    try { await request('cancel', {id: task.id}); await sync() }
    catch (e) { warn(message(e)) }
  }
  async function logout() {
    try { await request('logout', {}); clear(); await sync() }
    catch (e) { warn(message(e)) }
  }
  async function download() {
    const current = state()
    if (!current?.session) return
    try {
      const response = await request('export', undefined, {'X-Version': current.version})
      const link = document.createElement('a')
      link.href = URL.createObjectURL(await response.blob())
      link.download = 'NEKOS-' + current.session.id + '.md'
      link.click()
      setTimeout(() => URL.revokeObjectURL(link.href), 30000)
    } catch (e) { warn(message(e)) }
  }
  return { state, session, active, online, locked, busy, connection, seconds, draft, setDraft,
    notice, warn, canLoad, before, earlier, sync, execute, perform, cancel, logout, download }
}

function message(error: unknown) {
  return error instanceof Error ? error.message : String(error)
}
