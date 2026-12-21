import { createEffect, createSignal, For, on, onCleanup, Show } from 'solid-js'
import { render } from 'solid-js/web'
import { createClient } from './client.ts'
import { createDialog } from './dialog.tsx'
import { createReader } from './reader.tsx'
import { quote, shortcut } from './actions.ts'
import { CommandHelp, Guide, Home, Icon, Status, titles, type Menu } from './controls.tsx'
import type { Result } from './boundary.ts'
import { Menus } from './menus.tsx'

type Confirmation = {
  title: string
  message: string
  preview?: string
  accept: string
  action: () => void
  append?: () => void
  logout?: boolean
}

function App() {
  let draft!: HTMLTextAreaElement
  const panel = createDialog()
  const [page, setPage] = createSignal<Menu>()
  const [back, setBack] = createSignal<Menu>()
  const [forkTurn, setForkTurn] = createSignal<number>()
  const [listingScenes, setListingScenes] = createSignal(false)
  const [confirmation, setConfirmation] = createSignal<Confirmation>()
  const [answer, setAnswer] = createSignal('')
  const [help, setHelp] = createSignal<Result['help']>(null)
  const [resetKey, reset] = createSignal(0)
  const [announcement, announce] = createSignal('')

  const client = createClient((data, change) => reader.publish(data, change), () => {
    close()
    announce('')
    reset(n => n + 1)
  })
  const { session, active, busy, locked, state, warn, hint, setHint } = client
  const reader = createReader(client, () => draft.focus(), turn => openPage('saves', undefined, turn))
  const retry = () => state()?.retry
  const subtitle = () => {
    const s = session()
    return s ? <><span>{s.scene || '自由故事'}</span> · 第 {s.count} 回合</> : state() ? '尚未选择存档' : '互动故事'
  }
  const reviewTurn = () => {
    const at = reader.viewTurn()
    return at != null && at < (session()?.count ?? 0) ? at : undefined
  }
  const reviewText = () => '回看' + (reviewTurn() ? '第 ' + reviewTurn() + ' 回合' : '开场') +
    ' · 回复接在第 ' + session()?.count + ' 回合后'
  const imageTurn = () => reader.viewTurn() ?? session()?.count ?? 0

  function close() {
    if (panel.isOpen()) panel.close()
    setPage(undefined)
    setBack(undefined)
    setConfirmation(undefined)
    setAnswer('')
    setHelp(null)
    setForkTurn(undefined)
    setListingScenes(false)
    reader.suspend(false)
  }
  function openPage(id: Menu, parent?: Menu, turn?: number) {
    if (client.online() && !client.confirming()) warn('')
    setBack(parent)
    setForkTurn(turn)
    if (id !== 'confirm') setConfirmation(undefined)
    setPage(id)
    reader.suspend(true)
    panel.show('start')
  }
  function goBack() {
    const target = back()
    if (target) openPage(target, target === 'home' ? undefined : 'home')
    else close()
  }
  function ask(value: Confirmation) {
    setConfirmation(value)
    openPage('confirm', page())
  }

  // A different tab can change the current target even with a modal open.
  // Drop stale actions once the new snapshot is published.
  createEffect(on(state, (next, previous) => {
    if (!next || !previous || previous.version === next.version) return
    const from = previous.session, to = next.session
    const switched = from?.id !== to?.id
    const changed = switched || from?.player !== to?.player
    if (changed) {
      reader.resume()
      draft.blur()
      reset(n => n + 1)
    }
    if (changed || page() === 'confirm' || page() === 'result') close()
    if (!switched && to && from && to.count > from.count) announce('第 ' + to.count + ' 回合已保存')
    if (changed && !client.notice()) warn('存档或角色已更新，请核对当前进度。', 'info')
  }))
  createEffect(() => {
    if (client.notice() && client.noticeKind() === 'success') {
      const timer = setTimeout(() => warn(''), 4500)
      onCleanup(() => clearTimeout(timer))
    }
  })
  function leave(event: BeforeUnloadEvent) {
    if (client.hasDrafts()) {
      event.preventDefault()
      event.returnValue = true
    }
  }
  window.addEventListener('beforeunload', leave)
  onCleanup(() => window.removeEventListener('beforeunload', leave))

  function useSuggestion(text: string) {
    client.setDraft(text)
    close()
    reader.compose()
  }
  async function run(input: string, options: { fromDraft?: boolean; hint?: string; confirmed?: boolean; preview?: string } = {}) {
    if (!input.trim() || busy()) return
    const { fromDraft, confirmed, hint, preview } = options
    let prefill: string | undefined, listing = false
    const original = session()?.id
    const version = state()?.version
    const source = page()
    const at = confirmed ? undefined : reviewTurn()
    await client.perform(async () => {
      const result = await client.execute(input, false, fromDraft, {reviewTurn: at, hint})
      // Only the host's command parser knows whether this input advances the story.
      if (result.confirmTurn) {
        if (at === undefined || at !== reviewTurn() || source !== page() || version !== state()?.version) return
        ask({title:'继续最新剧情', message:reviewText() + '。想从这里改写，请先分叉。',
          preview:fromDraft ? input : preview, accept:'续写最新', action:() => {
            if (version === state()?.version && at === reviewTurn()) {
              void run(input, {...options, confirmed:true})
            } else {
              close()
              warn('阅读位置或存档已变化，请核对后再操作。', 'info')
            }
          }})
        return
      }
      if (result.accepted) {
        reader.resume()
        if (result.options && original === session()?.id) openPage('ideas')
        else close()
        await client.sync()
        return
      }
      if (fromDraft && !result.notice && client.draft() === input) client.setDraft('')
      if (result.prefill) prefill = result.prefill
      else if (result.scenes || result.saves) {
        setListingScenes(!!result.scenes)
        listing = true
      } else {
        setHelp(result.help)
        openPage('result', page())
        setAnswer(result.text ?? '')
        if (result.notice) warn(result.notice)
      }
    })
    if (original !== session()?.id) return
    if (listing) openPage('saves')
    if (prefill) {
      const value = prefill, current = client.draft()
      if (current && current !== value) {
        ask({title:'编辑建议', message:'输入框中已有草稿。可以保留原文并另起一行，也可以替换整份草稿。',
          preview:value, accept:'替换草稿', action:() => useSuggestion(value),
          append:() => useSuggestion(current + '\n' + value)})
      } else useSuggestion(value)
    }
  }

  const send = () => { if (session()) void run(client.draft(), {fromDraft:true}) }
  const suggest = () => {
    const value = hint()
    if (!session()) return
    void run(value.trim() ? ':options -- ' + quote(value) : ':options', {hint:value})
  }
  function retryAction() {
    const task = retry()
    if (!task) return
    const ideas = task.kind === 'options'
    ask({title:ideas ? '重试生成建议' : '重试上次回合',
      message:(!ideas && reviewTurn() !== undefined ? reviewText() + '。' : '') +
        (ideas ? '按上次的方向重新生成建议。' : '按上次的输入重试。') + '后来修改的草稿会保留。',
      preview:task.input || (ideas ? '自由推荐' : '旁观一轮'), accept:'确认重试', action:() => void run(':retry', {confirmed:true})})
  }
  function retryImage() {
    const at = imageTurn()
    if (!at) return
    ask({title:'重新生成背景', message:'将为第 ' + at + ' 回合补齐缺少的背景，可能再次计费。故事进度不会改变。',
      accept:'确认生成', action:() => void run(':adv-retry ' + at)})
  }
  function logout() {
    ask({title:'解除配对', message:'将清空本页所有存档的未发草稿和建议方向。已保存的故事不会删除，主机上的生成会继续。再次使用需打开新配对链接。',
      logout:true, accept:'解除配对', action:() => { close(); void client.logout() }})
  }
  return <>
    <header>
      <button id="menu" aria-label="打开菜单" onClick={() => openPage('home')}>☰</button>
      <div><b>NEKOS</b>
        <Show when={session()}>{s => <span id="identity"><span>{s().player}</span></span>}</Show>
        <small id="subtitle">{subtitle()}</small>
      </div>
      <reader.Mode/>
      <span title={client.connection()} id="link" data-ok={String(client.online())}>{client.connection()}</span>
    </header>
    <span id="status-text" class="sr-only" role="status">{announcement()}</span>
    <Show when={!page()}><Status client={client} modal={false}/></Show>
    <reader.Readers/>
    <footer id="composer" hidden={!session() || (reader.ready() && !reader.writing())}
      onKeyDown={e => { if (e.key === 'Escape' && !e.isComposing) reader.resume() }}>
      <Show when={reader.writing() && (reader.excerpt() || reviewTurn() !== undefined)}>
        <div id="reply-info">
          <Show when={reader.excerpt()}><div id="reply-context">{reader.excerpt()}</div></Show>
          <Show when={reviewTurn() !== undefined}>
            <div id="reviewing">
              <span>{reviewText()}</span>
              <button onClick={() => openPage('saves', undefined, reviewTurn())}>从此分叉</button>
            </div>
          </Show>
        </div>
      </Show>
      <nav aria-label="故事操作">
        <small id="author">以{session()?.player}发言</small>
        <button data-run=":continue" disabled={busy()} title="不发送当前草稿，让角色继续一回合"
          onClick={() => run(':continue', {preview:'旁观一轮'})}>旁观一轮</button>
        <button data-page="ideas" onClick={() => openPage('ideas')}>建议</button>
        <Show when={!reader.active()}><button data-page="saves" onClick={() => openPage('saves')}>存档</button></Show>
        <Show when={retry()}>{task =>
          <button data-run=":retry" disabled={busy()} onClick={retryAction}>
            {task().kind === 'turn' ? '重试回合' : '重试建议'}
          </button>
        }</Show>
        <reader.Jump/>
        <small id="shortcut">Ctrl / ⌘ + Enter 发送</small>
        <Show when={reader.writing()}><button id="resume" onClick={reader.resume}>收起</button></Show>
      </nav>
      <div class="row">
        <textarea id="draft" ref={draft} rows={1} placeholder="写下台词或动作"
          aria-label={'以' + (session()?.player ?? '当前角色') + '发言'} aria-describedby="shortcut"
          disabled={locked()} value={client.draft()} onInput={e => client.setDraft(e.currentTarget.value)}
          onKeyDown={e => shortcut(e, send)}/>
        <button class="primary" id="send" aria-label="发送" aria-keyshortcuts="Control+Enter Meta+Enter"
          disabled={busy() || !client.draft().trim()} onClick={send}><Icon name="send"/></button>
      </div>
    </footer>
    <panel.View id="panel" title={confirmation()?.title ?? (page() === 'result' && help() ? '网页命令' : titles[page() ?? 'home'])} onClose={close}
      onBack={back() ? goBack : undefined}
      status={<Show when={page()}><Status client={client} modal={true}/></Show>}>
      <section id="home" hidden={page() !== 'home'}>
        <Home selected={!!session()} adv={reader.active()} open={id => openPage(id, 'home')}/>
      </section>
      <section id="ideas" hidden={page() !== 'ideas'}>
        <Show when={reviewTurn() !== undefined}>
          <p class="review-note">建议依据最新剧情生成。{reviewText()}。</p>
        </Show>
        <p class="tip">想让{session()?.player}做什么？留空可自由推荐。</p>
        <div class="idea-request">
          <textarea id="hint" rows={1} aria-label="故事方向" placeholder="比如，约大家出去散步" value={hint()}
            onInput={e => setHint(e.currentTarget.value)} onKeyDown={e => shortcut(e, suggest)}/>
          <button class="primary" id="suggest" disabled={busy() || !session()} onClick={suggest}>生成建议</button>
        </div>
        <div id="options">
          <For each={session()?.options}>{(item, i) => <div class="idea">
            <div><p>{item.input}</p><Show when={item.note}><small>{item.note}</small></Show></div>
            <div class="row">
              <button disabled={busy()} aria-label={'直接发送第 ' + (i()+1) + ' 条建议'}
                onClick={() => run(':choose ' + (i()+1), {preview:item.input})}>直接发送</button>
              <button disabled={busy()} aria-label={'编辑第 ' + (i()+1) + ' 条建议'}
                onClick={() => run(':choose --edit ' + (i()+1))}>编辑</button>
            </div>
          </div>}</For>
        </div>
        <Show when={!session()?.options.length && !active()}>
          <p class="tip">建议会显示在这里。生成后可先编辑，也可以直接发送。</p>
        </Show>
      </section>
      <Menus page={page()} client={client} forkTurn={forkTurn()} imageTurn={imageTurn()} retryImage={retryImage}
        listingScenes={listingScenes()} run={run} logout={logout} resetKey={resetKey()}/>
      <section id="guide" hidden={page() !== 'guide'}>
        <Guide client={client} run={run}/>
      </section>
      <section id="result" hidden={page() !== 'result'}>
        <Show when={help()} fallback={<pre id="answer">{answer()}</pre>}>
          {groups => <CommandHelp groups={groups()}/>}
        </Show>
      </section>
      <Show when={confirmation()} keyed>{action =>
        <section id="confirm">
          <p id="confirm-text">{action.message}</p>
          <Show when={action.preview}><pre id="preview">{action.preview}</pre></Show>
          <div class="row">
            <button class="quiet" onClick={goBack}>取消</button>
            <Show when={action.append}><button id="append" onClick={() => action.append?.()}>追加到草稿</button></Show>
            <button id="accept" class={action.logout ? 'danger' : 'primary'}
              disabled={action.logout ? !client.online() : busy()} onClick={action.action}>{action.accept}</button>
          </div>
        </section>
      }</Show>
    </panel.View>
  </>
}

render(App, document.body)
if ('serviceWorker' in navigator) void navigator.serviceWorker.register('/sw.js')
