import { createEffect, createSignal, flush, Match, onFlush, onSettled, Show, Switch } from 'solid-js'
import { render } from '@solidjs/web'
import { Choices, StageChoices } from './choices.tsx'
import { createClient } from './client.ts'
import { bindDisplay } from './display.ts'
import { Debug } from './menus/debug.tsx'
import { CommandHelp, Guide } from './menus/guide.tsx'
import { MenuList, titles, type Menu } from './menus/home.tsx'
import { Player } from './menus/player.tsx'
import { Saves } from './menus/saves.tsx'
import { Settings } from './menus/settings.tsx'
import { Status } from './menus/status.tsx'
import type { Result } from './protocol/boundary.ts'
import { loadContent } from './protocol/catalog.ts'
import { commands } from './protocol/commands.ts'
import { createReader } from './reader.tsx'
import { Reply } from './reply.tsx'
import { IconButton } from './ui/Button.tsx'
import { ConfirmationView, type Confirmation } from './ui/Confirmation.tsx'
import { createDialog } from './ui/Dialog.tsx'

function App(notice: string, host: string) {
  bindDisplay()
  let draft!: HTMLTextAreaElement
  const panel = createDialog()
  const [page, setPage] = createSignal<Menu>()
  const [back, setBack] = createSignal<Menu>()
  const [forkTurn, setForkTurn] = createSignal<number>()
  const [listingScenes, setListingScenes] = createSignal(false)
  const [confirmation, setConfirmation] = createSignal<Confirmation>()
  const [answer, setAnswer] = createSignal('')
  const [help, setHelp] = createSignal<Result['help']>(null)
  const [announcement, announce] = createSignal('')

  const client = createClient((data, change) => reader.publish(data, change), () => {
    close()
    announce('')
  }, host)
  const { session, active, busy, locked, state, warn, hint, setHint } = client
  const reader = createReader(client, () => draft.focus({ preventScroll: true }),
    turn => openPage('saves', undefined, turn), () => openPage('ideas'))
  const [editingHint, setEditingHint] = createSignal(false)
  const stageIdeas = () => reader.ready() && page() === 'ideas'
  const choosing = () => stageIdeas() && !!session()?.options.length && !editingHint()
  const dialogPage = () => stageIdeas() ? undefined : page()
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
    reader.setPanelPause(null)
  }
  function openPage(id: Menu, parent?: Menu, turn?: number) {
    if (client.online() && !client.confirming()) warn('')
    if (id === 'ideas' && page() !== 'ideas') setEditingHint(false)
    setBack(parent)
    setForkTurn(turn)
    if (id !== 'confirm') setConfirmation(undefined)
    setPage(id)
    reader.setPanelPause(id === 'ideas' ? 'reading' : 'all')
    if (reader.ready() && id === 'ideas') {
      if (panel.isOpen()) panel.close()
    } else {
      panel.show('start')
    }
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

  const readerMode = () => !reader.active() ? 'text' : reader.ready() ? 'adv-stage' : 'adv-empty'
  const hasNotice = () => !page() && !!state() && !!client.notice()

  createEffect(readerMode, mode => {
    document.body.dataset.reader = mode
    document.body.classList.toggle('reading-adv', mode !== 'text')
    return () => {
      delete document.body.dataset.reader
      document.body.classList.remove('reading-adv')
    }
  })

  createEffect(hasNotice, shown => {
    if (shown) document.body.dataset.hasNotice = ''
    else delete document.body.dataset.hasNotice
    return () => { delete document.body.dataset.hasNotice }
  })

  createEffect(reader.stageHidden, hidden => {
    if (hidden) document.body.dataset.stageHidden = ''
    else delete document.body.dataset.stageHidden
    return () => { delete document.body.dataset.stageHidden }
  })

  createEffect(dialogPage, current => {
    if (!current) {
      if (panel.isOpen()) panel.close()
      return
    }
    // If reader.ready() drops while page === 'ideas', reopen the regular modal
    // dialog so the suggestions view and any fallback notice stay reachable.
    onFlush(() => {
      if (dialogPage() === current && !panel.isOpen()) panel.show('start')
    })
  })

  // A different tab can change the current target even with a modal open.
  // Drop stale actions once the new snapshot is published.
  createEffect(state, (next, previous) => {
    if (!next || !previous || previous.version === next.version) return
    const from = previous.session, to = next.session
    const switched = from?.id !== to?.id
    const changed = switched || from?.player !== to?.player
    // Read the published edit and close stale native dialogs after the DOM commit.
    onFlush(() => {
      if (!hint()) setEditingHint(false)
      if (changed) {
        reader.resume()
        draft.blur()
      }
      if (changed || page() === 'confirm' || page() === 'result') close()
      if (!switched && to && from && to.count > from.count) announce('第 ' + to.count + ' 回合已保存')
      if (changed && !client.notice()) warn('存档或角色已更新，请核对当前进度。', 'info')
    })
  })
  createEffect(() => client.noticeKind() === 'success' && client.notice(), notice => {
    if (!notice) return
    const timer = setTimeout(() => warn(''), 4500)
    return () => clearTimeout(timer)
  })
  function leave(event: BeforeUnloadEvent) {
    if (client.hasDrafts()) {
      event.preventDefault()
      event.returnValue = true
    }
  }
  onSettled(() => {
    window.addEventListener('beforeunload', leave)
    return () => window.removeEventListener('beforeunload', leave)
  })

  function useSuggestion(text: string) {
    client.setDraft(text)
    close()
    reader.compose()
  }
  async function run(input: string, options: {
    fromDraft?: boolean; hint?: string; confirmed?: boolean; preview?: string; directChoice?: boolean
  } = {}) {
    if (!input.trim() || busy()) return
    const { fromDraft, confirmed, hint, preview } = options
    let prefill: string | undefined, listing = false
    const original = session()?.id
    const version = state()?.version
    const source = page()
    const at = confirmed ? undefined : reviewTurn()
    const leaveChoices = options.directChoice && at === undefined
    await client.perform(async () => {
      // A new turn can arrive by SSE before the HTTP reply, or without it.
      // Unpause the reader first, but keep the choices for a review confirmation.
      if (leaveChoices) {
        close()
        flush()
        reader.resume()
      }
      const result = await client.execute(input, false, fromDraft, { reviewTurn: at, hint })
      // Only the host's command parser knows whether this input advances the story.
      if (result.confirmTurn) {
        if (at === undefined || at !== reviewTurn() || source !== page() || version !== state()?.version) return
        ask({
          title: '继续最新剧情', message: reviewText() + '。想从这里改写，请先分叉。',
          preview: fromDraft ? input : preview, accept: '续写最新', action: () => {
            if (version === state()?.version && at === reviewTurn()) {
              void run(input, { ...options, confirmed: true })
            } else {
              close()
              warn('阅读位置或存档已变化，请核对后再操作。', 'info')
            }
          }
        })
        return
      }
      if (result.accepted) {
        if (!leaveChoices) {
          if (!result.options || source !== 'ideas') reader.resume()
          if (result.options && original === session()?.id) openPage('ideas')
          else close()
        }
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
        ask({
          title: '编辑建议', message: '输入框中已有草稿。可以保留原文并另起一行，也可以替换整份草稿。',
          preview: value, accept: '替换草稿', action: () => useSuggestion(value),
          append: () => useSuggestion(current + '\n' + value)
        })
      } else useSuggestion(value)
    }
  }

  const send = () => { if (session()) void run(client.draft(), { fromDraft: true }) }
  const suggest = () => {
    const value = hint()
    if (!session()) return
    void run(commands.options(value), { hint: value })
  }
  function retryAction() {
    const task = retry()
    if (!task) return
    const ideas = task.kind === 'options'
    ask({
      title: ideas ? '重试生成建议' : '重试上次回合',
      message: (!ideas && reviewTurn() !== undefined ? reviewText() + '。' : '') +
        (ideas ? '按上次的方向重新生成建议。' : '按上次的输入重试。') + '后来修改的草稿会保留。',
      preview: task.input || (ideas ? '自由推荐' : '旁观一轮'), accept: '确认重试', action: () => void run(commands.retry(), { confirmed: true })
    })
  }
  function retryImage() {
    const at = imageTurn()
    if (!at) return
    ask({
      title: '重新生成背景', message: '将为第 ' + at + ' 回合补齐缺少的背景，可能再次计费。故事进度不会改变。',
      accept: '确认生成', action: () => void run(commands.advRetry(at))
    })
  }
  function logout() {
    ask({
      title: '解除配对', message: '将清空本页所有存档的未发草稿和建议方向。已保存的故事不会删除，主机上的生成会继续。再次使用需打开新配对链接。',
      logout: true, accept: '解除配对', action: () => { close(); void client.logout() }
    })
  }
  return <>
    <header>
      <IconButton id="menu" icon="menu" aria-label="打开菜单" onClick={() => openPage('home')}/>
      <div><b>NEKOS</b>
        <Show when={session()}>{s => <span id="identity"><span>{s().player}</span></span>}</Show>
        <small id="subtitle">{subtitle()}</small>
      </div>
      <reader.Mode/>
      <span title={client.connection()} id="link" data-ok={String(client.online())}>{client.connection()}</span>
    </header>
    <span id="status-text" class="sr-only" role="status">{announcement()}</span>
    <Show when={!page()}><Status client={client} modal={false} theme={reader.ready() ? 'adv' : 'text'}/></Show>
    <reader.Readers/>
    <Reply mode={reader.writing() ? 'stage' : reader.active() ? 'empty' : 'text'}
      hidden={!session() || (reader.ready() ? !reader.writing() : reader.active() && !!client.pendingReply())}
      player={session()?.player} busy={busy()} locked={locked()} retry={retry()?.kind} hasJump={reader.hasJump()}
      review={reviewTurn() === undefined ? undefined : {
        latest: session()!.count, description: reviewText(),
        onFork: () => openPage('saves', undefined, reviewTurn())
      }}
      value={client.draft()} draftRef={field => { draft = field }} onInput={client.setDraft} onSend={send}
      onContinue={() => void run(commands.continueTurn(), { preview: '旁观一轮' })}
      onHistory={reader.history} onResume={reader.resume} onRetry={retryAction}
      onIdeas={() => openPage('ideas')} onSaves={() => openPage('saves')}>
      <reader.Jump/>
    </Reply>
    <Show when={stageIdeas()}>
      <StageChoices choosing={choosing()} player={session()?.player}
        review={reviewTurn() === undefined ? undefined : reviewText()}
        items={session()?.options ?? []} busy={busy() || !session()} locked={locked()} active={!!active()}
        hint={hint()} onHint={setHint} onSuggest={suggest}
        onSend={(number, text) => void run(commands.choose(number), { preview: text, directChoice: true })}
        onEdit={number => void run(commands.choose(number, true))}
        onRefresh={() => void run(commands.options())}
        onToggle={() => setEditingHint(!editingHint())}
        onReply={() => { close(); reader.compose() }}
        onBack={back() ? goBack : undefined}
        onClose={close}
        fallbackFocus={() => { if (reader.writing()) draft.focus({ preventScroll: true }); else reader.focus() }}
        status={<Status client={client} modal={true}/>}/>
    </Show>
    <panel.View id="panel" theme={reader.active() ? 'adv' : 'text'}
      size={dialogPage() === 'home' ? 'menu' : 'normal'}
      title={confirmation()?.title ?? (dialogPage() === 'result' && help() ? '网页命令' : titles[dialogPage() ?? 'home'])}
      onClose={() => { if (dialogPage()) close() }}
      onBack={back() ? goBack : undefined}
      status={<Show when={dialogPage()}><Status client={client} modal={true}/></Show>}>
      <Switch>
        <Match when={dialogPage() === 'home'}>
          <section id="home">
            <MenuList selected={!!session()} adv={reader.active()} open={id => openPage(id, 'home')}/>
          </section>
        </Match>
        <Match when={dialogPage() === 'ideas'}>
          <Choices stage={false} choosing={false}
            player={session()?.player} review={reviewTurn() === undefined ? undefined : reviewText()}
            items={session()?.options ?? []} busy={busy() || !session()} active={!!active()}
            hint={hint()} onHint={setHint} onSuggest={suggest}
            onSend={(number, text) => void run(commands.choose(number), { preview: text, directChoice: true })}
            onEdit={number => void run(commands.choose(number, true))}/>
        </Match>
        <Match when={dialogPage() === 'saves'}>
          <Saves client={client} forkTurn={forkTurn()} imageTurn={imageTurn()} retryImage={retryImage}
            listingScenes={listingScenes()} run={run} logout={logout}/>
        </Match>
        <Match when={dialogPage() === 'player'}>
          <Player client={client} forkTurn={forkTurn()} imageTurn={imageTurn()} retryImage={retryImage}
            listingScenes={listingScenes()} run={run} logout={logout}/>
        </Match>
        <Match when={dialogPage() === 'settings'}>
          <Settings client={client} forkTurn={forkTurn()} imageTurn={imageTurn()} retryImage={retryImage}
            listingScenes={listingScenes()} run={run} logout={logout}/>
        </Match>
        <Match when={dialogPage() === 'debug'}>
          <Debug client={client} forkTurn={forkTurn()} imageTurn={imageTurn()} retryImage={retryImage}
            listingScenes={listingScenes()} run={run} logout={logout}/>
        </Match>
        <Match when={dialogPage() === 'guide'}>
          <section id="guide">
            <Guide notice={notice} client={client} run={run}/>
          </section>
        </Match>
        <Match when={dialogPage() === 'result'}>
          <section id="result">
            <Show when={help()} fallback={<pre id="answer">{answer()}</pre>}>
              {groups => <CommandHelp groups={groups()}/>}
            </Show>
          </section>
        </Match>
        <Match when={dialogPage() === 'confirm' && confirmation()} keyed>{action =>
          <ConfirmationView value={action} onCancel={goBack} disabled={action.logout ? !client.online() : busy()}/>
        }</Match>
      </Switch>
    </panel.View>
  </>
}

void loadContent().then(({ notice, host }) => {
  if (!host) throw Error('缺少主机标识')
  render(() => App(notice, host), document.body)
}).catch(() => {
  document.getElementById('startup')!.textContent = '无法载入作品信息，请检查主机连接并刷新。'
})
if ('serviceWorker' in navigator) void navigator.serviceWorker.register('/sw.js')
