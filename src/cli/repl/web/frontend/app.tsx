import { createSignal, For, Show } from 'solid-js'
import { render } from 'solid-js/web'
import { createClient } from './client.ts'
import { createDialog } from './dialog.tsx'
import { createReader } from './reader.tsx'
import type { Result } from './boundary.ts'

const titles = {home:'NEKOS', ideas:'建议', saves:'存档', player:'角色', settings:'设置', debug:'调试 · 含剧透', result:'命令结果'}
type Menu = keyof typeof titles
const views = {'状态':'state','前情':'context','配置':'config','模型会话':'lanes','消耗与尝试':'attempts','调用详情':'attempt','请求输入':'attempt --input','历史':'history','建议':'options','ADV 换景':'adv','规划':'planning','背景':'planning background','关系':'planning relationships','戏剧':'drama','抽选':'drama draw','演进':'drama history','规划原文':'planning json','戏剧原文':'drama json','建议原文':'options json','换景原文':'adv json'};

function quote(value: string) { return "'" + value.replaceAll("'", "'\\''") + "'" }

function Settings() {
  function setting(key: string, initial: string, apply: (value: string) => void) {
    const value = localStorage.getItem(key) || initial
    apply(value)
    return {value, onChange(event: Event) {
      const next = (event.currentTarget as HTMLSelectElement).value
      localStorage.setItem(key, next)
      apply(next)
    }}
  }
  const style = document.documentElement.style
  const size = setting('size', '18', value => style.setProperty('--size', value + 'px'))
  const theme = setting('theme', 'auto', value => { style.colorScheme = value === 'auto' ? 'light dark' : value })
  return <>
    <label>阅读字号<select id="size" {...size}>
      <option>16</option><option>18</option><option>20</option><option>22</option><option>24</option>
    </select></label>
    <label>主题<select id="theme" {...theme}>
      <option value="auto">跟随系统</option><option value="light">浅色</option><option value="dark">深色</option>
    </select></label>
  </>
}

function App() {
  let draft!: HTMLTextAreaElement, hint!: HTMLTextAreaElement
  let character!: HTMLInputElement, turn!: HTMLInputElement, query!: HTMLInputElement
  const panel = createDialog()
  let details!: HTMLDetailsElement
  const [page, setPage] = createSignal<Menu>()
  const [answer, setAnswer] = createSignal('')
  const [summary, setSummary] = createSignal('')
  const [raw, setRaw] = createSignal('')
  const [saves, setSaves] = createSignal<Result['saves']>(null)
  const [scenes, setScenes] = createSignal<Result['scenes']>(null)
  const client = createClient((data, change) => reader.publish(data, change), () => {
    close()
    hint.value = character.value = turn.value = ''
    setSaves(null)
    setScenes(null)
  })
  const { session, active, busy, locked, state, warn } = client
  const focusDraft = () => { if (!locked()) draft.focus() }
  const reader = createReader(client, focusDraft, () => openPage('saves'))
  const subtitle = () => {
    const s = session()
    return s ? (s.scene || '自由故事') + ' · 第 ' + s.count + ' 回合' : state() ? '尚未选择存档' : '互动故事'
  }

  function close() {
    if (panel.isOpen()) panel.close()
    setPage(undefined)
    reader.suspend(false)
    setAnswer('')
    setSummary('')
    setRaw('')
  }
  function openPage(id: Menu, result?: Result) {
    setPage(id)
    panel.show('start')
    reader.suspend(true)
    if (id === 'saves') {
      setSaves(null)
      setScenes(null)
      void client.perform(async () => {
        const version = state()?.version
        const saved = result?.saves ?? (await client.execute(':session list')).saves
        const listed = result?.scenes ?? (await client.execute(':scene list')).scenes
        if (version !== state()?.version || page() !== 'saves') return
        setSaves(saved)
        setScenes(listed)
      })
    }
    if (id === 'debug') inspect(':debug state')
  }

  async function run(input: string, fromDraft = false) {
    if (!input.trim()) return
    let listing: Result | undefined
    let focus = false
    await client.perform(async () => {
      const result = await client.execute(input, false, fromDraft)
      if (result.accepted) {
        reader.resume()
        if (result.options) openPage('ideas')
        else close()
        await client.sync()
      } else if (result.prefill) {
        client.setDraft(result.prefill)
        close()
        focus = true
      } else {
        if (fromDraft && !result.notice && client.draft() === input) client.setDraft('')
        if (result.scenes || result.saves) listing = result
        else {
          openPage('result')
          setAnswer(result.text ?? '')
          warn(result.notice ?? '')
        }
      }
    })
    if (listing) openPage('saves', listing)
    if (focus) reader.compose()
  }

  function inspect(command = query.value) {
    void client.perform(async () => {
      query.value = command
      setSummary('查询中…')
      setRaw('')
      details.open = false
      try {
        const res = await client.execute(command, true)
        if (page() !== 'debug' || !state()) return
        setSummary(res.notice ?? (res.raw ? '已读取调试数据，展开查看。' : res.text ?? ''))
        if (res.raw) setRaw(res.text ?? '')
      } catch (e) { setSummary(''); throw e }
    })
  }
  function suggest() {
    const value = hint.value
    void run(value.trim() ? ':options -- ' + quote(value) : ':options')
  }
  function switchPlayer() {
    const name = character.value.trim()
    if (name) void run(':player -- ' + quote(name))
  }
  function fork() { if (turn.reportValidity()) void run(':fork ' + turn.value) }
  const enter = (action: () => void) => (e: KeyboardEvent) => {
    if (e.key === 'Enter' && !e.isComposing) { e.preventDefault(); action() }
  }
  function Progress() {
    return <div id="progress" hidden={!active() || !client.online()}>
      <span id="phase">{active()?.phase} · {client.seconds()} 秒</span>
      <button id="cancel" hidden={!active()?.cancel} onClick={client.cancel}>取消</button>
    </div>
  }
  function MenuButton(props: {id: Menu, label?: string}) {
    return <button data-page={props.id} onClick={() => openPage(props.id)}>{props.label ?? titles[props.id]}</button>
  }
  return <>
    <header>
      <button id="menu" aria-label="打开菜单" onClick={() => openPage('home')}>☰</button>
      <div><b>NEKOS</b><small id="subtitle">{subtitle()}</small></div>
      <reader.Mode/>
      <span title={client.connection()} id="link" data-ok={String(client.online())}>{client.connection()}</span>
    </header>
    <div id="notice" role="status" hidden={!state() || !client.notice()}>{client.notice()}</div>
    <reader.Readers/>
    <Show when={page() !== 'ideas'}><Progress/></Show>
    <footer id="composer" hidden={!state() || (reader.ready() && !reader.writing())}
      onKeyDown={e => { if (e.key === 'Escape' && !e.isComposing) reader.resume() }}>
      <nav>
        <button data-run=":continue" disabled={busy()} onClick={() => run(':continue')}>继续</button>
        <MenuButton id="ideas"/>
        <button data-run=":retry" disabled={busy()} onClick={() => run(':retry')}>重试</button>
        <Show when={!reader.active()}><MenuButton id="saves"/></Show>
        <Show when={reader.writing()}><button id="resume" onClick={reader.resume}>收起</button></Show>
      </nav>
      <div class="row">
        <textarea id="draft" ref={draft} rows={1} placeholder="输入台词、动作或 :命令"
          disabled={locked()} value={client.draft()} onInput={e => client.setDraft(e.currentTarget.value)}/>
        <button class="primary" id="send" aria-label="发送" disabled={busy()} onClick={() => run(client.draft(), true)}>↑</button>
      </div>
    </footer>
    <panel.View id="panel" title={titles[page() ?? 'home']} onClose={close}>
      <section id="home" hidden={page() !== 'home'}>
        <MenuButton id="ideas"/><MenuButton id="saves" label="存档与分叉"/>
        <MenuButton id="player"/><MenuButton id="settings"/><MenuButton id="debug"/>
      </section>
      <section id="ideas" hidden={page() !== 'ideas'}>
        <Show when={page() === 'ideas'}><Progress/></Show>
        <div class="idea-request">
          <textarea ref={hint} id="hint" rows={1} aria-label="故事方向" placeholder="想把故事引向哪里？（可留空）"/>
          <button class="primary" id="suggest" disabled={busy()} onClick={suggest}>生成建议</button>
        </div>
        <div id="options">
          <For each={session()?.options}>{(item, i) => <div class="idea">
            <div><p>{item.input}</p><Show when={item.note}><small>{item.note}</small></Show></div>
            <div class="row">
              <button disabled={busy()} onClick={() => run(':choose ' + (i()+1))}>直接发送</button>
              <button disabled={busy()} onClick={() => run(':choose --edit ' + (i()+1))}>编辑</button>
            </div>
          </div>}</For>
        </div>
      </section>
      <section id="saves" hidden={page() !== 'saves'}>
        <div id="branch" hidden={!session()}><h3>分叉到新存档</h3><div class="row">
          <input ref={turn} id="turn" type="number" min="0" max={session()?.count} value={session()?.count ?? ''}
            placeholder="保留到第几轮" onKeyDown={enter(fork)}/>
          <button id="fork" disabled={busy()} onClick={fork}>分叉</button>
        </div></div>
        <h3>切换存档</h3><div id="list">
          <Show when={saves()?.length === 0}><small>还没有存档</small></Show>
          <For each={saves()}>{s =>
            <button disabled={busy()} onClick={() => run(':session load -- ' + quote(s.id))}>
              {s.scene || '自由故事'} · {s.count} 回合<small>{s.player} · {s.time} · {s.id.slice(-8)}</small>
            </button>
          }</For>
        </div>
        <h3>选择场景开始</h3><div id="scenes">
          <For each={scenes()}>{s =>
            <button disabled={busy()} onClick={() => run(':session new -- ' + quote(s.id))}>{s.title}</button>
          }</For>
          <Show when={scenes()}><button disabled={busy()} onClick={() => run(':session new')}>空白开局</button></Show>
        </div>
      </section>
      <section id="player" hidden={page() !== 'player'}>
        <p id="current">当前角色 · {session()?.player || '未选择'}</p>
        <input id="character" ref={character} placeholder="输入角色名" onKeyDown={enter(switchPlayer)}/>
        <button id="switch" disabled={busy()} onClick={switchPlayer}>切换角色</button>
      </section>
      <section id="settings" hidden={page() !== 'settings'}>
        <Settings/><p id="connection">{location.host} · {client.connection()}</p>
        <button id="export" disabled={!session() || !client.online()} onClick={client.download}>下载当前分支 Markdown</button>
        <button id="logout" onClick={client.logout}>解除配对</button>
      </section>
      <section id="debug" hidden={page() !== 'debug'}>
        <div id="views"><For each={Object.entries(views)}>{([label, cmd]) =>
          <button disabled={busy()} onClick={() => inspect(':debug ' + cmd)}>{label}</button>
        }</For></div>
        <div class="row">
          <input id="query" ref={query} value=":debug state" aria-label="只读调试命令" onKeyDown={enter(inspect)}/>
          <button id="inspect" disabled={busy()} onClick={() => inspect()}>查询</button>
        </div>
        <pre id="summary">{summary()}</pre>
        <details id="details" ref={details} hidden={!raw()}><summary>展开原始数据</summary><pre id="raw">{raw()}</pre></details>
      </section>
      <section id="result" hidden={page() !== 'result'}><pre id="answer">{answer()}</pre></section>
      <p id="warning" role="alert">{client.notice()}</p>
    </panel.View>
  </>
}

render(App, document.body)
if ('serviceWorker' in navigator) void navigator.serviceWorker.register('/sw.js')
