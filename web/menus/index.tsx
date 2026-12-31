import { createEffect, createMemo, createSignal, onFlush, onSettled, Show } from 'solid-js'
import type { JSX } from '@solidjs/web'
import type { createClient } from '../client.ts'
import { Button } from '../ui/Button.tsx'
import { Field } from '../ui/Field.tsx'
import styles from './menus.module.css'

export type MenuClient = ReturnType<typeof createClient>

export type MenuProps = {
  client: MenuClient
  forkTurn?: number
  imageTurn: number
  retryImage: () => void
  listingScenes?: boolean
  run: (input: string) => Promise<void>
  logout: () => void
}

export function shortId(id: string) {
  return id.slice(-8)
}

export function turnName(turn: number) {
  return turn === 0 ? '开场' : '第 ' + turn + ' 回合'
}

export function Target(props: Pick<MenuProps, 'client'>) {
  return <Show when={props.client.session()}>{s =>
    <p class={styles.target}><strong>{s().scene || '自由故事'}</strong>
      <span>最新进度 · {turnName(s().count)}</span>
    </p>
  }</Show>
}

export function RetryNote(props: Pick<MenuProps, 'client'>) {
  return <Show when={props.client.state()?.retry}>{retry =>
    <small class={styles.changeNote}>切换后将无法重试上次的{retry().kind === 'turn' ? '回合' : '建议'}。</small>
  }</Show>
}

export function ActionField(props: {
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

export function MenuStatus(props: { children: JSX.Element; retry?: () => void; busy: boolean; retryLabel?: string }) {
  return <div class={styles.status} data-menu-status="" role="status">
    {props.children}
    <Show when={props.retry}>
      <Button size="sm" disabled={props.busy} onClick={() => props.retry?.()}>{props.retryLabel ?? '重试'}</Button>
    </Show>
  </div>
}

// Reads wait for the foreground operation to finish. Never install a late result
// after unmount or after the snapshot version / connection changes.
export function panelRead(client: MenuClient, clear: () => void,
                          read: (current: () => boolean) => Promise<void>) {
  let mounted = true
  onSettled(() => () => { mounted = false })
  const visit = createMemo(() => ({ version: client.state()?.version, online: client.online() }))
  const [phase, setPhase] = createSignal<'waiting' | 'reading' | 'ready' | 'failed'>('waiting')
  const reload = () => setPhase('waiting')
  createEffect(visit, () => {
    clear()
    setPhase('waiting')
  })
  createEffect(() => phase() === 'waiting' && !client.busy() ? visit() : null, key => {
    if (!key) return
    const current = () => mounted && key === visit()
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
