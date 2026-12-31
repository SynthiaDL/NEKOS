import { createEffect, For, onSettled, Show } from 'solid-js'
import type { JSX } from '@solidjs/web'
import { shortcut } from './ui/keyboard.ts'
import { Button, IconButton } from './ui/Button.tsx'
import { TextArea } from './ui/Field.tsx'
import { Icon } from './ui/Icon.tsx'
import { createScrollArea } from './ui/ScrollArea.tsx'
import styles from './choices.module.css'

type Choice = { input: string; note: string | null }
type ListProps = {
  stage: boolean
  items: readonly Choice[]
  busy: boolean
  onSend: (number: number, text: string) => void
  onEdit: (number: number) => void
}

function ChoiceText(props: { item: Choice }) {
  return <>
    <span class={styles.copy}>{props.item.input}</span>
    <Show when={props.item.note}>{note => <small class={styles.note}>{note()}</small>}</Show>
  </>
}

// Keep the one-based choice number and text together when requesting a send.
// The parent owns any confirmation and determines the actual destination.
export function ChoiceList(props: ListProps & { id?: string; hidden?: boolean }) {
  return <div id={props.id} hidden={props.hidden} class={[styles.list, props.stage ? styles.stage : styles.text]}>
    <For each={props.items}>{(item, index) => {
      const number = () => index() + 1
      const send = () => props.onSend(number(), item.input)
      const edit = () => props.onEdit(number())
      const editLabel = () => '编辑第 ' + number() + ' 条建议'
      return <div class={styles.item} data-choice="">
        <Show when={props.stage} fallback={<>
          <div class={styles.description}><ChoiceText item={item}/></div>
          <div class={styles.actions}>
            <Button disabled={props.busy} aria-label={'直接发送第 ' + number() + ' 条建议'} onClick={send}>直接发送</Button>
            <Button disabled={props.busy} aria-label={editLabel()} onClick={edit}>编辑</Button>
          </div>
        </>}>
          <button type="button" class={styles.send} disabled={props.busy} title="直接发送" onClick={send}>
            <ChoiceText item={item}/>
          </button>
          <button type="button" class={styles.edit} disabled={props.busy} aria-label={editLabel()} title="编辑建议" onClick={edit}>
            <Icon name="edit"/>
          </button>
        </Show>
      </div>
    }}</For>
  </div>
}

type ChoiceProps = ListProps & {
  hidden?: boolean
  choosing: boolean
  player?: string | null
  review?: string
  active: boolean
  hint: string
  onHint: (value: string) => void
  onSuggest: () => void
}

export function Choices(props: ChoiceProps) {
  return <section id="ideas" hidden={props.hidden} class={props.stage ? styles.stage : styles.text}>
    <Show when={props.review}>{review =>
      <p class={styles.review} data-choice-review="">建议依据最新剧情生成。{review()}。</p>
    }</Show>
    <p class={[styles.tip, props.choosing && styles.choiceTip]} data-choice-tip={props.choosing ? '' : undefined}>
      <Show when={props.choosing} fallback={'想让' + (props.player ?? '当前角色') + '做什么？留空可自由推荐。'}>
        <span>{props.player}</span> · 点选直接发送
      </Show>
    </p>
    <div class={styles.request} hidden={props.choosing}>
      <TextArea id="hint" rows={1} aria-label="故事方向" placeholder="比如，约大家出去散步" value={props.hint}
        onInput={event => props.onHint(event.currentTarget.value)}
        onKeyDown={event => shortcut(event, () => { if (!props.busy) props.onSuggest() })}/>
      <Button id="suggest" variant="primary" disabled={props.busy} onClick={() => props.onSuggest()}>生成建议</Button>
    </div>
    <ChoiceList id="options" hidden={props.stage && !props.choosing} stage={props.stage}
      items={props.items} busy={props.busy} onSend={props.onSend} onEdit={props.onEdit}/>
    <Show when={!props.stage && !props.items.length && !props.active}>
      <p class={styles.empty}>建议会显示在这里。生成后可先编辑，也可以直接发送。</p>
    </Show>
  </section>
}

export function ChoiceActions(props: {
  hasItems: boolean
  choosing: boolean
  busy: boolean
  locked: boolean
  onRefresh: () => void
  onToggle: () => void
  onReply: () => void
}) {
  return <>
    <Show when={props.hasItems}>
      <Show when={props.choosing}>
        <Button variant="quiet" size="sm" disabled={props.busy} title="自由推荐，不发送暂存的方向"
          onClick={() => props.onRefresh()}>换一组</Button>
      </Show>
      <Button variant="quiet" size="sm" onClick={() => props.onToggle()}>
        {props.choosing ? '写方向' : '看建议'}
      </Button>
    </Show>
    <Button variant="quiet" size="sm" disabled={props.locked} onClick={() => props.onReply()}>自由回复</Button>
  </>
}

type StageChoicesProps = Omit<ChoiceProps, 'stage' | 'hidden'> & {
  id?: string
  locked: boolean
  status?: JSX.Element
  fallbackFocus?: () => void
  onRefresh: () => void
  onToggle: () => void
  onReply: () => void
  onBack?: () => void
  onClose: () => void
}

// ADV stage choices use a dedicated native modal dialog in the top layer so
// underlying stage/header controls become inert and focus returns cleanly.
export function StageChoices(props: StageChoicesProps) {
  let overlay!: HTMLDialogElement
  let sheet!: HTMLDivElement
  const scroll = createScrollArea()
  const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null
  let pressedOutside = false
  let disposing = false

  const isOutside = (target: EventTarget | null) => target === overlay || target === sheet

  createEffect(() => props.choosing ? 'choosing' : 'hint', mode => {
    document.body.dataset.stageChoices = mode
    scroll.reset('start')
  })

  onSettled(() => {
    document.body.dataset.stageChoices = props.choosing ? 'choosing' : 'hint'
    if (!overlay.open) overlay.showModal()
    sheet.focus({ preventScroll: true })
    scroll.reset('start')
    return () => {
      disposing = true
      // Clear visibility suppression BEFORE closing the modal so the trigger
      // element is visible and non-inert when focus returns to it.
      delete document.body.dataset.stageChoices
      if (overlay.open) overlay.close()
      if (previousFocus && previousFocus.isConnected &&
          (!document.activeElement || document.activeElement === document.body || overlay.contains(document.activeElement))) {
        previousFocus.focus({ preventScroll: true })
      }
      if (!document.activeElement || document.activeElement === document.body) {
        props.fallbackFocus?.()
      }
    }
  })

  return <dialog id={props.id ?? 'stage-choices'} ref={overlay} class={styles.overlay}
    aria-label="建议" data-theme="adv"
    onCancel={event => {
      event.preventDefault()
      props.onClose()
    }}
    onClose={() => { if (!disposing && !overlay.open) props.onClose() }}
    onPointerDown={event => { pressedOutside = isOutside(event.target) }}
    onPointerCancel={() => { pressedOutside = false }}
    onClick={event => {
      if (pressedOutside && isOutside(event.target)) props.onClose()
      pressedOutside = false
    }}>
    <div ref={sheet} class={styles.sheet} tabindex="-1">
      <div class={styles.status}>{props.status}</div>
      <scroll.View class={styles.body}>
        <Choices stage={true} choosing={props.choosing} player={props.player} review={props.review}
          items={props.items} busy={props.busy} active={props.active}
          hint={props.hint} onHint={props.onHint} onSuggest={props.onSuggest}
          onSend={props.onSend} onEdit={props.onEdit}/>
      </scroll.View>
      <header class={styles.bar}>
        <Show when={props.onBack}>{goBack =>
          <Button class={styles.back} data-action="return" variant="quiet" onClick={() => goBack()()}>
            <Icon name="back"/>返回
          </Button>
        }</Show>
        <ChoiceActions hasItems={!!props.items.length} choosing={props.choosing}
          busy={props.busy} locked={props.locked} onRefresh={props.onRefresh}
          onToggle={props.onToggle} onReply={props.onReply}/>
        <IconButton class={styles.close} icon="close" aria-label="关闭" data-action="close" onClick={() => props.onClose()}/>
      </header>
    </div>
  </dialog>
}
