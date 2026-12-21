import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, untrack } from 'solid-js'
import { quote } from './actions.ts'
import type { Result } from './boundary.ts'
import type { createClient } from './client.ts'
import { formatTime } from './format.ts'
import { readPreference, temporaryPreferences, writePreference } from './preferences.ts'

type Props = {
  client: ReturnType<typeof createClient>
  page: string | undefined
  forkTurn?: number
  imageTurn: number
  retryImage: () => void
  listingScenes?: boolean
  run: (input: string) => Promise<void>
  logout: () => void
  resetKey: number
}

const shortId = (id: string) => id.slice(-8)
const turnName = (turn: number) => turn === 0 ? '开场' : '第 ' + turn + ' 回合'

function Target(props: Props) {
  return <Show when={props.client.session()}>{s =>
    <p class="menu-target"><strong>{s().scene || '自由故事'}</strong>
      <span>最新进度 · {turnName(s().count)}</span>
    </p>
  }</Show>
}

function RetryNote(props: Props) {
  return <Show when={props.client.state()?.retry}>{retry =>
    <small class="change-note">切换后将无法重试上次的{retry().kind === 'turn' ? '回合' : '建议'}。</small>
  }</Show>
}

function Branch(props: Props) {
  const { client } = props
  const latest = () => client.session()?.count ?? 0
  // Follow a changing head only until the player picks a turn or starts editing.
  const [entry, setEntry] = createSignal<string>()
  const [invalid, setInvalid] = createSignal(false)
  const value = () => entry() ?? String(props.forkTurn ?? latest())
  const target = createMemo(() => {
    const n = Number(value())
    return /^\d+$/.test(value()) && Number.isSafeInteger(n) && n <= latest() ? n : null
  })
  const preview = () => {
    const n = target()
    if (n === null) return '请填写 0 至 ' + latest() + ' 之间的整数。'
    const source = n === props.forkTurn ? '回看选中的' : n && n === latest() ? '最新的' : ''
    return '从' + source + turnName(n) + (n ? '后' : '') + '续写，原存档不变。'
  }
  function fork() {
    const n = target()
    if (n === null) { setInvalid(true); return }
    // Quote the indexed selector to keep '#' out of the shell comment grammar.
    void props.run(':fork ' + quote('#' + n))
  }
  return <>
    <Target {...props}/>
    <form class="branch-form" onSubmit={event => { event.preventDefault(); fork() }}>
      <label for="turn">保留回合数</label>
      <input id="turn" type="text" inputmode="numeric" autocomplete="off" aria-describedby="fork-preview"
        aria-invalid={invalid() && target() === null} value={value()} onInput={event => {
          setEntry(event.currentTarget.value)
          setInvalid(false)
        }}/>
      <button class="primary" id="fork" disabled={client.busy()}>分叉到新档</button>
    </form>
    <small id="fork-preview" role="status">{preview()}<Show when={target()}>填 0 回到开场。</Show></small>
  </>
}

// Reads wait for the foreground operation to finish. Never install a late result
// into a new visit to the same panel, even when the version is unchanged.
function panelRead(props: Props, page: 'saves' | 'debug', clear: () => void,
                   read: (current: () => boolean) => Promise<void>) {
  const { client } = props
  const [phase, setPhase] = createSignal<'closed' | 'waiting' | 'reading' | 'ready' | 'failed'>('closed')
  const opened = createMemo(() => props.page === page)
  const version = createMemo(() => client.state()?.version)
  let visit = 0
  createEffect(on([opened, version, client.online], () => {
    visit++
    clear()
    setPhase(opened() ? 'waiting' : 'closed')
  }))
  createEffect(() => {
    if (phase() !== 'waiting' || client.busy()) return
    setPhase('reading')
    const key = visit
    const current = () => key === visit
    void untrack(() => client.perform(async () => {
      try {
        await read(current)
        if (current()) setPhase('ready')
      } catch (e) {
        if (!current()) return
        setPhase('failed')
        throw e
      }
    }))
  })
  const reload = () => setPhase('waiting')
  function Status() {
    return <Show when={phase() !== 'ready'}>
      <div class="menu-status" role="status">
        {phase() === 'failed' ? '暂时无法读取。' :
          !client.online() ? '重新连接后会自动读取。' :
          phase() === 'reading' ? '正在读取…' : '当前操作结束后会自动读取。'}
        <Show when={phase() === 'failed'}><button disabled={client.busy()} onClick={reload}>重试</button></Show>
      </div>
    </Show>
  }
  return { Status, reload, ready: () => phase() === 'ready', failed: () => phase() === 'failed' }
}

function Saves(props: Props) {
  const { client } = props
  const [tab, setTab] = createSignal<'load' | 'new' | 'fork'>('load')
  const [saves, setSaves] = createSignal<Result['saves']>(null)
  const [scenes, setScenes] = createSignal<Result['scenes']>(null)
  const [message, setMessage] = createSignal('')
  const [filter, setFilter] = createSignal('')
  const list = panelRead(props, 'saves', () => {
    setSaves(null)
    setScenes(null)
    setMessage('')
  }, async current => {
    // The server serializes command reads. Keep the other list usable when
    // one fails, e.g. a missing scene directory must not hide existing saves.
    let failure: unknown
    const notices: string[] = []
    for (const source of ['session', 'scene'] as const) {
      if (!current()) return
      try {
        const result = await client.list(source)
        if (!current()) return
        if (source === 'session') setSaves(result.saves)
        else setScenes(result.scenes)
        if (result.notice) notices.push(result.notice)
      } catch (error) { failure = error }
    }
    if (!current()) return
    if (failure) throw failure
    setMessage(notices.join('\n'))
  })
  createEffect(on(() => props.page === 'saves', opened => {
    if (!opened) return
    const s = client.session()
    setTab(!s || props.listingScenes ? 'new' : props.forkTurn !== undefined ? 'fork' : 'load')
    setFilter('')
  }))
  const visible = createMemo(() => {
    const term = filter().trim().toLowerCase()
    return (saves() ?? []).filter(s => [s.scene || '自由故事', s.player, shortId(s.id)]
      .some(value => value?.toLowerCase().includes(term)))
  })
  return <section id="saves" hidden={props.page !== 'saves'}>
    <div class="save-tabs" role="group" aria-label="存档操作">
      <button data-save-page="load" aria-pressed={tab() === 'load'} onClick={() => setTab('load')}>切换存档</button>
      <button data-save-page="new" aria-pressed={tab() === 'new'} onClick={() => setTab('new')}>新建故事</button>
      <Show when={client.session()}>
        <button data-save-page="fork" aria-pressed={tab() === 'fork'} onClick={() => setTab('fork')}>分叉</button>
      </Show>
    </div>
    <list.Status/>
    <Show when={tab() !== 'load' || (saves()?.length ?? 0) > 1}><RetryNote {...props}/></Show>
    <Show when={list.ready() && (message() || !saves() || !scenes())}>
      <div class="menu-status" role="status">{message() || '部分内容暂时无法读取。'}
        <button disabled={client.busy()} onClick={list.reload}>重新读取</button>
      </div>
    </Show>
    <div hidden={tab() !== 'load'}>
      <Show when={(saves()?.length ?? 0) > 4}>
        <input aria-label="筛选存档" type="search" placeholder="搜索故事、角色或存档编号"
          value={filter()} onInput={event => setFilter(event.currentTarget.value)}/>
      </Show>
      <div id="list" role="group" aria-label="存档按创建时间从新到旧排列">
        <Show when={saves() && !visible().length}>
          <p>{saves()?.length ? '没有匹配的存档。' : '还没有存档，请选择「新建故事」。'}</p>
        </Show>
        <For each={visible()}>{s => {
          const current = () => client.session()?.id === s.id
          return <button aria-current={current() ? 'true' : undefined}
            disabled={client.busy() || current()} onClick={() => void props.run(':session load -- ' + quote(s.id))}>
            <span class="save-title"><strong>{s.scene || '自由故事'}</strong>
              <Show when={current()}><span class="current-tag">当前</span></Show>
            </span>
            <span class="save-meta"><span>{s.player || '未选择角色'}</span>
              <span>{turnName(s.count)}</span><time dateTime={s.time} title="故事时间">{formatTime(s.time)}</time>
            </span>
            <span class="save-origin">
              <span>{s.parent && s.forkTurn !== null ? '源自 ' + shortId(s.parent) + ' · ' + turnName(s.forkTurn) : '原始存档'}</span>
              <code>{shortId(s.id)}</code>
            </span>
          </button>
        }}</For>
      </div>
    </div>
    <div hidden={tab() !== 'new'}>
      <Show when={scenes() && !scenes()?.length}><p>没有可用场景，仍可从空白故事开始。</p></Show>
      <div id="scenes">
        <For each={scenes()}>{scene =>
          <button disabled={client.busy()} onClick={() => void props.run(':session new -- ' + quote(scene.id))}>
            <strong>{scene.title}</strong>
            <Show when={scene.summary}><small>{scene.summary}</small></Show>
          </button>
        }</For>
        <Show when={list.ready() || list.failed()}>
          <button disabled={client.busy()} onClick={() => void props.run(':session new')}>
            <strong>空白开局</strong><small>自己写下第一句，或让故事先走一步。</small>
          </button>
        </Show>
      </div>
    </div>
    <div id="branch" hidden={tab() !== 'fork' || !client.session()}>
      <Show when={props.page === 'saves' && client.session()}><Branch {...props}/></Show>
    </div>
  </section>
}

function Player(props: Props) {
  const { client } = props
  const [name, setName] = createSignal('')
  const roster = createMemo(() => {
    const names = client.state()?.roster ?? []
    const current = client.session()?.player
    return current && !names.includes(current) ? [current, ...names] : names
  })
  createEffect(on(() => props.resetKey, () => setName('')))
  const selectable = () => !client.busy() && !!client.session() && !!name().trim() &&
    name().trim() !== client.session()?.player
  return <section id="player" hidden={props.page !== 'player'}>
    <Target {...props}/>
    <p id="current">当前角色 · {client.session()?.player || '未选择'}</p>
    <div class="roster">
      <For each={roster()}>{person =>
        <Show when={person === client.session()?.player} fallback={
          <button aria-pressed={person === name()} onClick={() => setName(person)}>{person}</button>
        }>
          <span class="current-player" aria-current="true">{person}<span class="current-tag">当前</span></span>
        </Show>
      }</For>
    </div>
    <label for="character">新主控角色</label>
    <form class="row" onSubmit={event => {
      event.preventDefault()
      if (selectable()) void props.run(':player -- ' + quote(name().trim()))
    }}>
      <input id="character" value={name()} placeholder="输入完整姓名"
        onInput={event => setName(event.currentTarget.value)}/>
      <button class="primary" id="switch" disabled={!selectable()}>切换角色</button>
    </form>
    <Show when={name().trim() && name().trim() !== client.session()?.player}>
      <Show when={!client.state()?.roster.includes(name().trim())}>
        <small>将使用自定义角色名，请核对拼写。</small>
      </Show>
      <Show when={client.draft()}><small>草稿会保留，请核对署名后再发送。</small></Show>
      <RetryNote {...props}/>
    </Show>
  </section>
}

const sizes = ['16', '18', '20', '22', '24']
const themes = {auto: '跟随系统', light: '浅色', dark: '深色'}
function Settings(props: Props) {
  const { client } = props
  const root = document.documentElement.style
  const initialSize = readPreference('size'), initialTheme = readPreference('theme')
  const [size, setSize] = createSignal(initialSize && sizes.includes(initialSize) ? initialSize : '18')
  const [theme, setTheme] = createSignal(initialTheme && Object.hasOwn(themes, initialTheme) ? initialTheme : 'auto')
  const syncColor = () => {
    const meta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]')
    if (meta) meta.content = getComputedStyle(document.body).backgroundColor
  }
  createEffect(() => { root.setProperty('--size', size() + 'px') })
  createEffect(() => {
    root.colorScheme = theme() === 'auto' ? 'light dark' : theme()
    syncColor()
  })
  onMount(() => {
    const dark = matchMedia('(prefers-color-scheme: dark)')
    dark.addEventListener('change', syncColor)
    onCleanup(() => dark.removeEventListener('change', syncColor))
  })
  return <section id="settings" hidden={props.page !== 'settings'}>
    <label>阅读字号<select id="size" value={size()} onChange={event => {
      setSize(event.currentTarget.value)
      writePreference('size', size())
    }}>
      <For each={sizes}>{v => <option value={v}>{v} 像素</option>}</For>
    </select></label>
    <label>主题<select id="theme" value={theme()} onChange={event => {
      setTheme(event.currentTarget.value)
      writePreference('theme', theme())
    }}>
      <For each={Object.entries(themes)}>{([value, text]) => <option value={value}>{text}</option>}</For>
    </select></label>
    <p class="reader-sample">晨光洒在窗台，门铃轻响。</p>
    <Show when={temporaryPreferences()}>
      <small role="status">浏览器限制了本地存储，显示偏好仅在当前页面生效。</small>
    </Show>
    <Show when={client.session()}>{s => <>
      <section class="story-setting">
        <div>
          <h3>场景背景</h3>
          <small id="image-help">背景没显示时，先在 ADV 里重新播放本页。<Show when={props.imageTurn > 0} fallback="开场无需重新生成。">仍缺图时可在这里重新生成，可能再次收费。切换存档或角色会停止生成。</Show>
          </small>
        </div>
        <button id="retry-image" aria-describedby="image-help"
          disabled={props.imageTurn <= 0 || client.busy()} onClick={props.retryImage}>
          {props.imageTurn > 0 ? '重试第 ' + props.imageTurn + ' 回合的背景…' : '重试生成背景'}
        </button>
      </section>
      <section class="story-setting">
        <div>
          <h3>下载当前分支</h3>
          <small>{s().scene || '自由故事'} · {turnName(s().count)}</small>
          <small>文件不含开场和草稿，请妥善保管。</small>
        </div>
        <button id="export" disabled={!client.online() || client.downloading()}
          onClick={client.download}>{client.downloading() ? '正在下载…' :
            s().count ? '下载 Markdown' : '下载空白记录（0 回合）'}</button>
      </section>
    </>}</Show>
    <div class="connection-settings">
      <span id="connection">{client.connection()}</span>
      <Show when={client.state()}><button class="danger" id="logout" onClick={() => props.logout()}
        disabled={!client.online()}>解除配对</button></Show>
    </div>
  </section>
}

const common = { '状态':'state', '前情':'context', '历史':'history', '建议':'options', 'ADV 换景':'adv' }
const groups = [
  ['生成统计', { '配置':'config','模型会话':'lanes','消耗与尝试':'attempts','调用详情':'attempt','请求输入':'attempt --input' }],
  ['剧情规划', { '规划':'planning','背景':'planning background','关系':'planning relationships','戏剧':'drama','抽选':'drama draw','演进':'drama history' }],
  ['原始数据', { '规划原文':'planning json','戏剧原文':'drama json','建议原文':'options json','换景原文':'adv json' }]
] as const

function Debug(props: Props) {
  const { client } = props
  let raw!: HTMLDetailsElement, extra!: HTMLDetailsElement, heading!: HTMLHeadingElement
  const [query, setQuery] = createSignal(':debug state')
  const [selection, select] = createSignal('状态')
  const [result, setResult] = createSignal<Result>()
  let manual = false
  const request = panelRead(props, 'debug', () => {
    setQuery(':debug state')
    select('状态')
    setResult(undefined)
    raw.open = extra.open = manual = false
  }, async current => {
    const response = await client.execute(query(), true)
    if (!current()) return
    setResult(response)
    if (manual) queueMicrotask(() => {
      if (!current()) return
      heading.focus({preventScroll:true})
      heading.scrollIntoView({block:'start'})
    })
  })
  function inspect(name: string, command: string) {
    if (client.busy() || !command.trim()) return
    manual = true
    raw.open = false
    setQuery(command)
    select(name)
    setResult(undefined)
    request.reload()
  }
  function Views(p: {items: Record<string, string>}) {
    return <div class="view-buttons">
      <For each={Object.entries(p.items)}>{([label, cmd]) =>
        <button aria-pressed={label === selection()} disabled={client.busy()}
          onClick={() => inspect(label, ':debug ' + cmd)}>{label}</button>
      }</For>
    </div>
  }
  return <section id="debug" hidden={props.page !== 'debug'}>
    <Target {...props}/>
    <div id="views">
      <Views items={common}/>
      <details id="debug-more" ref={extra}>
        <summary>更多视图和只读命令</summary>
        <For each={groups}>{([group, items]) => <>
          <h3>{group}</h3><Views items={items}/>
        </>}</For>
        <label for="query">只读调试命令</label>
        <form class="row" onSubmit={event => { event.preventDefault(); inspect('自定义查询', query()) }}>
          <input id="query" value={query()} onInput={event => setQuery(event.currentTarget.value)}/>
          <button id="inspect" disabled={client.busy() || !query().trim()}>查询</button>
        </form>
      </details>
    </div>
    <request.Status/>
    <div hidden={!result()} class="debug-output">
      <h3 tabindex="-1" ref={heading} role="status">{selection()} · 查询结果</h3>
      <pre id="summary">{result()?.notice ?? (result()?.raw ? '已读取调试数据，展开查看。' : result()?.text || '暂无数据。')}</pre>
      <details id="details" ref={raw} hidden={!result()?.raw}>
        <summary>展开原始数据</summary><pre id="raw">{result()?.raw ? result()?.text : ''}</pre>
      </details>
    </div>
  </section>
}

export function Menus(props: Props) {
  return <>
    <Saves {...props}/>
    <Player {...props}/>
    <Settings {...props}/>
    <Debug {...props}/>
  </>
}
