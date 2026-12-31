import { Show } from 'solid-js'
import { formatTime } from '../format.ts'
import { Button } from '../ui/Button.tsx'
import styles from './History.module.css'

export function HistoryHeading(props: {title: string, time?: string | null, player?: string}) {
  return <>
    <h3 class={styles.heading}>
      {props.title}
      <Show when={props.time} keyed>{time =>
        <time datetime={time} title={'剧情时间 · ' + time}>{formatTime(time)}</time>
      }</Show>
    </h3>
    <Show when={props.player}><p class={styles.preface}>你　{props.player}</p></Show>
  </>
}

type EntryProps = {
  index: number
  kind: 'input' | 'action' | 'speech' | 'narration'
  speaker?: string | null
  text: string
  current: boolean
  onPointerDown?: (event: PointerEvent) => void
  onSelect: (index: number, event: MouseEvent) => void
}

export function HistoryEntry(props: EntryProps) {
  return <button type="button" class={styles.entry} data-page-index={props.index} data-kind={props.kind}
    aria-current={props.current ? 'page' : undefined}
    onPointerDown={event => props.onPointerDown?.(event)} onClick={event => props.onSelect(props.index, event)}>
    <span class={styles.speaker}>
      <Show when={props.kind === 'input'}><span class={props.speaker ? styles.player : undefined}>你</span></Show>
      <Show when={props.kind === 'action'}>你的动作</Show>
      <Show when={props.kind === 'narration'}>旁白</Show>
      <Show when={props.speaker}>{props.speaker}：</Show>
    </span>
    <span class={styles.text}>{props.text}</span>
  </button>
}

export function HistoryNavigation(props: {
  canLoad: boolean
  earlierLabel: string
  error?: string
  onEarlier: () => void
  onLatest: () => void
}) {
  return <nav class={styles.navigation} aria-label="回合导航">
    <Button id="adv-earlier" variant="quiet" size="sm" disabled={!props.canLoad}
      title={props.error || undefined} onClick={() => props.onEarlier()}>{props.earlierLabel}</Button>
    <Button id="adv-latest" variant="outline" size="sm" onClick={() => props.onLatest()}>最新回合</Button>
  </nav>
}
