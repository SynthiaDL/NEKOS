import { For, Show } from 'solid-js'
import { shortcut } from '../actions.ts'
import { Button } from './Button.tsx'
import { TextArea } from './Field.tsx'
import { Icon } from './Icon.tsx'
import styles from './Choices.module.css'

type Choice = {input: string; note: string | null}
type ListProps = {
  stage: boolean
  items: readonly Choice[]
  busy: boolean
  onSend: (number: number, text: string) => void
  onEdit: (number: number) => void
}

function ChoiceText(props: {item: Choice}) {
  return <>
    <span class={styles.copy}>{props.item.input}</span>
    <Show when={props.item.note}>{note => <small class={styles.note}>{note()}</small>}</Show>
  </>
}

// Keep the one-based choice number and text together when requesting a send.
// The parent owns any confirmation and determines the actual destination.
export function ChoiceList(props: ListProps & {id?: string; hidden?: boolean}) {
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
  hidden: boolean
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
