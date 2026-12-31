import { Show } from 'solid-js'
import type { JSX } from '@solidjs/web'
import { shortcut } from './ui/keyboard.ts'
import { Button } from './ui/Button.tsx'
import { TextArea } from './ui/Field.tsx'
import { Icon } from './ui/Icon.tsx'
import styles from './reply.module.css'

type Props = {
  mode: 'text' | 'empty' | 'stage'
  hidden: boolean
  player?: string | null
  review?: { latest: number; description: string; onFork: () => void }
  retry?: 'turn' | 'options'
  hasJump?: boolean
  busy: boolean
  locked: boolean
  value: string
  draftRef: (field: HTMLTextAreaElement) => void
  onInput: (text: string) => void
  onSend: () => void
  onContinue: () => void
  onIdeas: () => void
  onSaves: () => void
  onRetry: () => void
  onHistory: () => void
  onResume: () => void
  children?: JSX.Element
}

// Keep the textarea mounted across mode changes and history visits so the
// browser retains its selection, scroll position and input composition.
export function Reply(props: Props) {
  const stage = () => props.mode === 'stage'
  const author = () => '以' + (props.player ?? '当前角色') + '发言'
  const canSend = () => !props.busy && !!props.value.trim()
  return <footer id="composer" hidden={props.hidden} data-mode={props.mode}
    data-theme={stage() ? 'adv' : 'text'} data-has-jump={props.hasJump ? '' : undefined}
    data-has-retry={props.retry ? '' : undefined} class={styles.composer}
    onKeyDown={event => {
      if (stage() && event.key === 'Escape' && !event.isComposing) props.onResume()
    }}>
    <nav class={styles.toolbar} aria-label="故事操作">
      <small id="author" class={styles.author}>
        <Show when={stage()} fallback={author()}>
          <strong>{props.player}</strong>
        </Show>
      </small>
      <Show when={stage()}>
        <Show when={props.review}>{review =>
          <div id="reviewing" class={styles.review}>
            <span title={review().description}>接续第 {review().latest} 回合</span>
            <Button variant="quiet" onClick={() => review().onFork()}>从此分叉</Button>
          </div>
        }</Show>
        <Button id="reply-history" variant="quiet" onClick={() => props.onHistory()}><Icon name="saves"/>回看</Button>
      </Show>
      <Button data-run=":continue" disabled={props.busy} title="不发送当前草稿，让角色继续一回合"
        onClick={() => props.onContinue()}>旁观一轮</Button>
      <Button data-page="ideas" onClick={() => props.onIdeas()}>建议</Button>
      <Show when={props.mode === 'text'}>
        <Button data-page="saves" onClick={() => props.onSaves()}>存档</Button>
      </Show>
      <Show when={props.retry}>{kind =>
        <Button data-run=":retry" disabled={props.busy} onClick={() => props.onRetry()}>
          {kind() === 'turn' ? '重试回合' : '重试建议'}
        </Button>
      }</Show>
      {props.children}
      <small id="shortcut" class={styles.shortcut}>Ctrl / ⌘ + Enter 发送</small>
      <Show when={stage()}>
        <Button id="resume" class={styles.resume} variant="quiet" onClick={() => props.onResume()}>
          收起<Icon name="collapse"/>
        </Button>
      </Show>
    </nav>
    <div class={styles.row}>
      <TextArea id="draft" class={styles.draft} ref={props.draftRef} rows={1}
        placeholder={stage() ? '你想怎么回应？' : '写下台词或动作'}
        aria-label={author()} aria-describedby="shortcut" disabled={props.locked} value={props.value}
        onInput={event => props.onInput(event.currentTarget.value)}
        onKeyDown={event => shortcut(event, () => { if (canSend()) props.onSend() })}/>
      <Button id="send" class={styles.send} variant="primary" aria-label="发送" aria-keyshortcuts="Control+Enter Meta+Enter"
        disabled={!canSend()} onClick={() => props.onSend()}>
        <Show when={stage()} fallback={<Icon name="send"/>}>发送<Icon name="forward"/></Show>
      </Button>
    </div>
  </footer>
}
