import { createMemo, createSignal, For, Show } from 'solid-js'
import { commands } from '../protocol/commands.ts'
import { Button } from '../ui/Button.tsx'
import { ActionField, RetryNote, Target, type MenuProps } from './index.tsx'
import styles from './menus.module.css'

export function Player(props: MenuProps) {
  const { client } = props
  const [name, setName] = createSignal('')
  const roster = createMemo(() => {
    const names = client.state()?.roster ?? []
    const current = client.session()?.player
    return current && !names.includes(current) ? [current, ...names] : names
  })
  const selectable = () => !client.busy() && !!client.session() && !!name().trim() &&
    name().trim() !== client.session()?.player
  return <section id="player" class={styles.player}>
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
      buttonId="switch" action="切换角色" disabled={!selectable()} submit={() => void props.run(commands.switchPlayer(name().trim()))}/>
    <Show when={name().trim() && name().trim() !== client.session()?.player}>
      <Show when={!client.state()?.roster.includes(name().trim())}>
        <small>将使用自定义角色名，请核对拼写。</small>
      </Show>
      <Show when={client.draft()}><small>草稿会保留，请核对署名后再发送。</small></Show>
      <RetryNote client={client}/>
    </Show>
  </section>
}
