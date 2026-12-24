import { createEffect, createMemo, createSignal, For, onFlush, onSettled, Show } from 'solid-js'
import { Tabs } from '@kobalte/core/tabs'
import type { JSX } from '@solidjs/web'
import { quote } from './actions.ts'
import type { Result } from './boundary.ts'
import type { createClient } from './client.ts'
import { formatTime } from './format.ts'
import { readPreference, temporaryPreferences, writePreference } from './preferences.ts'
import { Button } from './ui/Button.tsx'
import { Field, Select } from './ui/Field.tsx'
import styles from './menus.module.css'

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

function Target(props: Pick<Props, 'client'>) {
  return <Show when={props.client.session()}>{s =>
    <p class={styles.target}><strong>{s().scene || '自由故事'}</strong>
      <span>最新进度 · {turnName(s().count)}</span>
    </p>
  }</Show>
}

function RetryNote(props: Pick<Props, 'client'>) {
  return <Show when={props.client.state()?.retry}>{retry =>
    <small class={styles.changeNote}>切换后将无法重试上次的{retry().kind === 'turn' ? '回合' : '建议'}。</small>
  }</Show>
}

function ActionField(props: {
  id: string; label: string; value: string; placeholder?: string; code?: boolean
  buttonId: string; action: string; disabled: boolean
  setValue: (value: string) => void; submit: () => void
}) {
  return <form class={styles.actionField} onSubmit={event => {
    event.preventDefault()
    if (!props.disabled) props.submit()
  }}>
    <label for={props.id}>{props.label}</label>
    <Field id={props.id} class={props.code ? styles.query : undefined} value={props.value}
      placeholder={props.placeholder} onInput={event => props.setValue(event.currentTarget.value)}/>
    <Button type="submit" id={props.buttonId} variant="primary" disabled={props.disabled}>{props.action}</Button>
  </form>
}

function MenuStatus(props: {children: JSX.Element; retry?: () => void; busy: boolean; retryLabel?: string}) {
  return <div class={styles.status} data-menu-status="" role="status">
    {props.children}
    <Show when={props.retry}>
      <Button size="sm" disabled={props.busy} onClick={() => props.retry?.()}>{props.retryLabel ?? '重试'}</Button>
    </Show>
  </div>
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
    <Target client={client}/>
    <form class={styles.branchForm} onSubmit={event => { event.preventDefault(); fork() }}>
      <label for="turn">保留回合数</label>
      <Field id="turn" type="text" inputmode="numeric" autocomplete="off" aria-describedby="fork-preview"
        aria-invalid={invalid() && target() === null ? 'true' : 'false'} value={value()} onInput={event => {
          setEntry(event.currentTarget.value)
          setInvalid(false)
        }}/>
      <Button type="submit" variant="primary" id="fork" disabled={client.busy()}>分叉到新档</Button>
    </form>
    <small class={styles.forkPreview} id="fork-preview" role="status">{preview()}<Show when={target()}>填 0 回到开场。</Show></small>
  </>
}

// Reads wait for the foreground operation to finish. Never install a late result
// into a new visit to the same panel, even when the version is unchanged.
function panelRead(props: Props, page: 'saves' | 'debug', clear: () => void,
                   read: (current: () => boolean) => Promise<void>) {
  const { client } = props
  const opened = createMemo(() => props.page === page)
  const version = createMemo(() => client.state()?.version)
  const visit = createMemo(() => ({open: opened(), version: version(), online: client.online()}))
  const [phase, setPhase] = createSignal<'closed' | 'waiting' | 'reading' | 'ready' | 'failed'>(
    () => visit().open ? 'waiting' : 'closed')
  const reload = () => setPhase('waiting')
  createEffect(visit, clear)
  createEffect(() => phase() === 'waiting' && !client.busy() ? visit() : null, key => {
    if (!key) return
    const current = () => key === visit()
    // A reset or custom query must be committed before starting the read.
    onFlush(() => {
      if (!current() || client.busy()) return
      setPhase('reading')
      void client.perform(async () => {
        try {
          await read(current)
          if (current()) setPhase('ready')
        } catch (e) {
          if (!current()) return
          setPhase('failed')
          throw e
        }
      })
    })
  })
  function Status() {
    return <Show when={phase() !== 'ready'}>
      <MenuStatus busy={client.busy()} retry={phase() === 'failed' ? reload : undefined}>
        {phase() === 'failed' ? '暂时无法读取。' :
          !client.online() ? '重新连接后会自动读取。' :
          phase() === 'reading' ? '正在读取…' : '当前操作结束后会自动读取。'}
      </MenuStatus>
    </Show>
  }
  return { Status, reload, ready: () => phase() === 'ready', failed: () => phase() === 'failed' }
}

function StoryCard(props: {
  title: string; current?: boolean; busy: boolean; onChoose: () => void; children?: JSX.Element
}) {
  return <button type="button" class={styles.storyCard} aria-current={props.current ? 'true' : undefined}
    disabled={props.busy || props.current} onClick={() => props.onChoose()}>
    <span class={styles.cardTitle}><strong>{props.title}</strong>
      <Show when={props.current}><span class={styles.currentTag}>当前</span></Show>
    </span>
    {props.children}
  </button>
}

export function SaveCard(props: {
  save: NonNullable<Result['saves']>[number]; current: boolean; busy: boolean; onLoad: () => void
}) {
  return <StoryCard title={props.save.scene || '自由故事'} current={props.current}
    busy={props.busy} onChoose={props.onLoad}>
    <span class={styles.saveMeta}><span>{props.save.player || '未选择角色'}</span>
      <span>{turnName(props.save.count)}</span>
      <time datetime={props.save.time} title="故事时间">{formatTime(props.save.time)}</time>
    </span>
    <span class={styles.saveOrigin}>
      <span>{props.save.parent && props.save.forkTurn !== null ?
        '源自 ' + shortId(props.save.parent) + ' · ' + turnName(props.save.forkTurn) : '原始存档'}</span>
      <code>{shortId(props.save.id)}</code>
    </span>
  </StoryCard>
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
  const selected = createMemo(() => !!client.session())
  createEffect(() => {
    if (props.page !== 'saves') return
    return !selected() || props.listingScenes ? 'new' : props.forkTurn !== undefined ? 'fork' : 'load'
  }, initial => {
    if (!initial) return
    setTab(initial)
    setFilter('')
  })
  const visible = createMemo(() => {
    const term = filter().trim().toLowerCase()
    return (saves() ?? []).filter(s => [s.scene || '自由故事', s.player, shortId(s.id)]
      .some(value => value?.toLowerCase().includes(term)))
  })
  function switchTab(value: string) {
    if (value === 'load' || value === 'new' || (value === 'fork' && selected())) setTab(value)
  }
  return <Tabs as="section" id="saves" class={styles.saves} hidden={props.page !== 'saves'}
    value={tab()} onChange={switchTab}>
    <Tabs.List class={styles.tabs} aria-label="存档操作">
      <Tabs.Trigger data-save-page="load" value="load">切换存档</Tabs.Trigger>
      <Tabs.Trigger data-save-page="new" value="new">新建故事</Tabs.Trigger>
      <Show when={selected()}>
        <Tabs.Trigger data-save-page="fork" value="fork">分叉</Tabs.Trigger>
      </Show>
    </Tabs.List>
    <list.Status/>
    <Show when={tab() !== 'load' || (saves()?.length ?? 0) > 1}><RetryNote client={client}/></Show>
    <Show when={list.ready() && (message() || !saves() || !scenes())}>
      <MenuStatus busy={client.busy()} retry={list.reload} retryLabel="重新读取">
        {message() || '部分内容暂时无法读取。'}
      </MenuStatus>
    </Show>
    {/* Keep both the search text and an in-progress fork target when switching tabs. */}
    <Tabs.Content value="load" forceMount hidden={tab() !== 'load'}>
      <Show when={(saves()?.length ?? 0) > 4}>
        <Field aria-label="筛选存档" type="search" placeholder="搜索故事、角色或存档编号"
          value={filter()} onInput={event => setFilter(event.currentTarget.value)}/>
      </Show>
      <div class={styles.cardList} id="list" role="group" aria-label="存档按创建时间从新到旧排列">
        <Show when={saves() && !visible().length}>
          <p>{saves()?.length ? '没有匹配的存档。' : '还没有存档，请选择「新建故事」。'}</p>
        </Show>
        <For each={visible()}>{s =>
          <SaveCard save={s} current={client.session()?.id === s.id} busy={client.busy()}
            onLoad={() => void props.run(':session load -- ' + quote(s.id))}/>
        }</For>
      </div>
    </Tabs.Content>
    <Tabs.Content value="new" forceMount hidden={tab() !== 'new'}>
      <Show when={scenes() && !scenes()?.length}><p>没有可用场景，仍可从空白故事开始。</p></Show>
      <div class={styles.cardList} id="scenes">
        <For each={scenes()}>{scene =>
          <StoryCard title={scene.title} busy={client.busy()}
            onChoose={() => void props.run(':session new -- ' + quote(scene.id))}>
            <Show when={scene.summary}><small>{scene.summary}</small></Show>
          </StoryCard>
        }</For>
        <Show when={list.ready() || list.failed()}>
          <StoryCard title="空白开局" busy={client.busy()} onChoose={() => void props.run(':session new')}>
            <small>自己写下第一句，或让故事先走一步。</small>
          </StoryCard>
        </Show>
      </div>
    </Tabs.Content>
    <Show when={selected()}>
      <Tabs.Content value="fork" id="branch" forceMount hidden={tab() !== 'fork'}>
        <Show when={props.page === 'saves'}><Branch {...props}/></Show>
      </Tabs.Content>
    </Show>
  </Tabs>
}

function Player(props: Props) {
  const { client } = props
  const [name, setName] = createSignal('')
  const roster = createMemo(() => {
    const names = client.state()?.roster ?? []
    const current = client.session()?.player
    return current && !names.includes(current) ? [current, ...names] : names
  })
  createEffect(() => props.resetKey, () => { setName('') })
  const selectable = () => !client.busy() && !!client.session() && !!name().trim() &&
    name().trim() !== client.session()?.player
  return <section id="player" class={styles.player} hidden={props.page !== 'player'}>
    <Target client={client}/>
    <p id="current" class={styles.currentName}>当前角色 · {client.session()?.player || '未选择'}</p>
    <div class={styles.choices}>
      <For each={roster()}>{person =>
        <Show when={person === client.session()?.player} fallback={
          <Button size="sm" aria-pressed={person === name() ? 'true' : 'false'} onClick={() => setName(person)}>{person}</Button>
        }>
          <span class={styles.currentPlayer} aria-current="true">{person}<span class={styles.currentTag}>当前</span></span>
        </Show>
      }</For>
    </div>
    <ActionField id="character" label="新主控角色" value={name()} setValue={setName} placeholder="输入完整姓名"
      buttonId="switch" action="切换角色" disabled={!selectable()} submit={() => void props.run(':player -- ' + quote(name().trim()))}/>
    <Show when={name().trim() && name().trim() !== client.session()?.player}>
      <Show when={!client.state()?.roster.includes(name().trim())}>
        <small>将使用自定义角色名，请核对拼写。</small>
      </Show>
      <Show when={client.draft()}><small>草稿会保留，请核对署名后再发送。</small></Show>
      <RetryNote client={client}/>
    </Show>
  </section>
}

function SettingRow(props: {title: string; children: JSX.Element; action: JSX.Element}) {
  return <section class={styles.settingRow}>
    <div><h3>{props.title}</h3>{props.children}</div>
    {props.action}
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
  createEffect(size, value => { root.setProperty('--size', value + 'px') })
  createEffect(theme, value => {
    root.colorScheme = value === 'auto' ? 'light dark' : value
    syncColor()
  })
  onSettled(() => {
    const dark = matchMedia('(prefers-color-scheme: dark)')
    dark.addEventListener('change', syncColor)
    return () => dark.removeEventListener('change', syncColor)
  })
  return <section class={styles.settings} id="settings" hidden={props.page !== 'settings'}>
    <label>阅读字号<Select id="size" value={size()} onChange={event => {
      setSize(event.currentTarget.value)
      writePreference('size', event.currentTarget.value)
    }}>
      <For each={sizes}>{v => <option value={v}>{v} 像素</option>}</For>
    </Select></label>
    <label>主题<Select id="theme" value={theme()} onChange={event => {
      setTheme(event.currentTarget.value)
      writePreference('theme', event.currentTarget.value)
    }}>
      <For each={Object.entries(themes)}>{([value, text]) => <option value={value}>{text}</option>}</For>
    </Select></label>
    <p class={styles.sample}>晨光洒在窗台，门铃轻响。</p>
    <Show when={temporaryPreferences()}>
      <small role="status">浏览器限制了本地存储，显示偏好仅在当前页面生效。</small>
    </Show>
    <Show when={client.session()}>{s => <>
      <SettingRow title="场景背景" action={
        <Button id="retry-image" aria-describedby="image-help"
          disabled={props.imageTurn <= 0 || client.busy()} onClick={props.retryImage}>
          {props.imageTurn > 0 ? '重试第 ' + props.imageTurn + ' 回合的背景…' : '重试生成背景'}
        </Button>
      }>
        <small id="image-help">背景没显示时，先在 ADV 里重新播放本页。<Show when={props.imageTurn > 0} fallback="开场无需重新生成。">仍缺图时可在这里重新生成，可能再次收费。切换存档或角色会停止生成。</Show>
        </small>
      </SettingRow>
      <SettingRow title="下载当前分支" action={
        <Button id="export" disabled={!client.online() || client.downloading()}
          onClick={client.download}>{client.downloading() ? '正在下载…' :
            s().count ? '下载 Markdown' : '下载空白记录（0 回合）'}</Button>
      }>
        <small>{s().scene || '自由故事'} · {turnName(s().count)}</small>
        <small>文件不含开场和草稿，请妥善保管。</small>
      </SettingRow>
    </>}</Show>
    <div class={styles.connection}>
      <span id="connection">{client.connection()}</span>
      <Show when={client.state()}><Button variant="danger" id="logout" onClick={() => props.logout()}
        disabled={!client.online()}>解除配对</Button></Show>
    </div>
  </section>
}

const common = { '状态':'state', '前情':'context', '历史':'history', '建议':'options', 'ADV 演出':'adv' }
const groups = [
  ['生成统计', { '配置':'config','模型会话':'lanes','消耗与尝试':'attempts','调用详情':'attempt','请求输入':'attempt --input' }],
  ['剧情规划', { '规划':'planning','背景':'planning background','关系':'planning relationships','戏剧':'drama','抽选':'drama draw','演进':'drama history' }],
  ['原始数据', { '规划原文':'planning json','戏剧原文':'drama json','建议原文':'options json','演出原文':'adv json' }]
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
  })
  createEffect(result, response => {
    if (!manual || !response) return
    heading.focus({preventScroll:true})
    heading.scrollIntoView({block:'start'})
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
    return <div class={styles.choices}>
      <For each={Object.entries(p.items)}>{([label, cmd]) =>
        <Button size="sm" aria-pressed={label === selection() ? 'true' : 'false'} disabled={client.busy()}
          onClick={() => inspect(label, ':debug ' + cmd)}>{label}</Button>
      }</For>
    </div>
  }
  return <section id="debug" hidden={props.page !== 'debug'}>
    <Target client={client}/>
    <div id="views">
      <Views items={common}/>
      <details class={styles.debugMore} id="debug-more" ref={extra}>
        <summary>更多视图和只读命令</summary>
        <For each={groups}>{([group, items]) => <>
          <h3>{group}</h3><Views items={items}/>
        </>}</For>
        <ActionField id="query" label="只读调试命令" code value={query()} setValue={setQuery}
          buttonId="inspect" action="查询" disabled={client.busy() || !query().trim()}
          submit={() => inspect('自定义查询', query())}/>
      </details>
    </div>
    <request.Status/>
    <div hidden={!result()} class={styles.debugOutput}>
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
