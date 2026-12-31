import { Show } from 'solid-js'
import { Button } from './Button.tsx'
import styles from './Confirmation.module.css'

export type Confirmation = {
  title: string
  message: string
  preview?: string
  accept: string
  action: () => void
  append?: () => void
  logout?: boolean
}

export function ConfirmationView(props: {value: Confirmation; onCancel: () => void; disabled: boolean}) {
  return <section id="confirm" class={styles.confirm}>
    <p id="confirm-text">{props.value.message}</p>
    <Show when={props.value.preview}><pre id="preview">{props.value.preview}</pre></Show>
    <div class={styles.actions}>
      <Button variant="quiet" onClick={() => props.onCancel()}>取消</Button>
      <Show when={props.value.append}>
        <Button id="append" onClick={() => props.value.append?.()}>追加到草稿</Button>
      </Show>
      <Button id="accept" variant={props.value.logout ? 'danger' : 'primary'}
        disabled={props.disabled} onClick={() => props.value.action()}>{props.value.accept}</Button>
    </div>
  </section>
}
