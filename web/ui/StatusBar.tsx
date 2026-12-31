import { Show } from 'solid-js'
import { Button, IconButton } from './Button.tsx'
import type { ReaderTheme } from './Theme.tsx'
import styles from './StatusBar.module.css'

type Props = {
  modal: boolean
  theme?: ReaderTheme
  notice?: string
  kind: 'info' | 'success' | 'error'
  phase?: string
  seconds?: number
  onCancel?: () => void
  cancelDisabled?: boolean
  onDismiss: () => void
  onReconnect?: () => void
}

export function StatusBar(props: Props) {
  return <div id={props.modal ? 'panel-status' : 'status'} data-theme={props.theme} class={styles.status}>
    <div id={props.modal ? 'warning' : 'notice'} data-kind={props.kind} class={styles.notice}
      hidden={!props.notice} role={props.kind === 'error' ? 'alert' : 'status'}>
      <span>{props.notice}</span>
      <Show when={props.onReconnect} fallback={
        <IconButton icon="close" id="dismiss" aria-label="关闭提示" onClick={() => props.onDismiss()}/>
      }>
        <Button size="sm" onClick={() => props.onReconnect?.()}>重新同步</Button>
      </Show>
    </div>
    <div id="progress" class={styles.progress} hidden={!props.phase}>
      <span id="phase"><span role="status">{props.phase}</span>
        <Show when={props.seconds !== undefined}> · {props.seconds} 秒</Show>
      </span>
      <Button id="cancel" size="sm" hidden={!props.onCancel} disabled={props.cancelDisabled}
        onClick={() => props.onCancel?.()}>取消</Button>
    </div>
  </div>
}
