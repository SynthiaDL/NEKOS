import { createEffect, createMemo, createSignal, For, Show } from 'solid-js'
import { Tabs } from '@kobalte/core/tabs'
import type { JSX } from '@solidjs/web'
import { formatTime } from '../format.ts'
import type { Result } from '../protocol/boundary.ts'
import { commands } from '../protocol/commands.ts'
import { Button } from '../ui/Button.tsx'
import { Field } from '../ui/Field.tsx'
import { MenuStatus, panelRead, RetryNote, shortId, Target, turnName, type MenuProps } from './index.tsx'
import styles from './menus.module.css'

export function Branch(props: MenuProps) {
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
    void props.run(commands.fork(n))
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

export function Saves(props: MenuProps) {
  const { client } = props
  const selected = createMemo(() => !!client.session())
  const [tab, setTab] = createSignal<'load' | 'new' | 'fork'>(
    !selected() || props.listingScenes ? 'new' : props.forkTurn !== undefined ? 'fork' : 'load'
  )
  const [saves, setSaves] = createSignal<Result['saves']>(null)
  const [scenes, setScenes] = createSignal<Result['scenes']>(null)
  const [message, setMessage] = createSignal('')
  const [filter, setFilter] = createSignal('')
  const list = panelRead(client, () => {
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
  createEffect(selected, hasSession => {
    if (!hasSession && tab() === 'fork') setTab('new')
  })
  const visible = createMemo(() => {
    const term = filter().trim().toLowerCase()
    return (saves() ?? []).filter(s => [s.scene || '自由故事', s.player, shortId(s.id)]
      .some(value => value?.toLowerCase().includes(term)))
  })
  function switchTab(value: string) {
    if (value === 'load' || value === 'new' || (value === 'fork' && selected())) setTab(value)
  }
  return <Tabs as="section" id="saves" class={styles.saves}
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
            onLoad={() => void props.run(commands.loadSession(s.id))}/>
        }</For>
      </div>
    </Tabs.Content>
    <Tabs.Content value="new" forceMount hidden={tab() !== 'new'}>
      <Show when={scenes() && !scenes()?.length}><p>没有可用场景，仍可从空白故事开始。</p></Show>
      <div class={styles.cardList} id="scenes">
        <For each={scenes()}>{scene =>
          <StoryCard title={scene.title} busy={client.busy()}
            onChoose={() => void props.run(commands.newSession(scene.id))}>
            <Show when={scene.summary}><small>{scene.summary}</small></Show>
          </StoryCard>
        }</For>
        <Show when={list.ready() || list.failed()}>
          <StoryCard title="空白开局" busy={client.busy()} onChoose={() => void props.run(commands.newSession())}>
            <small>自己写下第一句，或让故事先走一步。</small>
          </StoryCard>
        </Show>
      </div>
    </Tabs.Content>
    <Show when={selected()}>
      <Tabs.Content value="fork" id="branch" forceMount hidden={tab() !== 'fork'}>
        <Branch {...props}/>
      </Tabs.Content>
    </Show>
  </Tabs>
}
