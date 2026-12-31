import { For, Show } from 'solid-js'
import type { HistoryPage } from './protocol/boundary.ts'
import { pageId, paragraphs } from './adv/paragraphs.ts'
import { formatTime, lineParts, playerAction } from './format.ts'
import { Button } from './ui/Button.tsx'

export function Transcript(props: { turn: number; body: string; input?: string }) {
  return <>
    <Show when={props.input}>{input =>
      <div class="input" aria-label="你的输入">
        <For each={paragraphs(input())}>{(line, i) => {
          const id = () => pageId(props.turn, 'input', i())
          const action = playerAction(line)
          return <p id={'story-' + id()} data-story-page={id()}>
            <Show when={action !== null} fallback={line}>
              <span class="action-label">你的动作</span><span class="player-action">{action}</span>
            </Show>
          </p>
        }}</For>
      </div>
    }</Show>
    <For each={paragraphs(props.body)}>{(line, i) => {
      const id = () => pageId(props.turn, 'body', i())
      const { time, narration, speaker, action, text } = lineParts(line)
      return <p id={'story-' + id()} data-story-page={id()} class={{ narration, 'story-time': !!time }}>
        <Show when={speaker}><strong class="speaker">{speaker}：</strong></Show>
        <Show when={action}><em class="action">（{action}）</em></Show>
        {time ? <time datetime={time} title={time}>{text}</time> : text}
      </p>
    }}</For>
  </>
}

export function Empty() {
  return <>
    <h3>写下第一句</h3>
    <p>输入台词或动作开始故事，也可以点<span>「旁观一轮」</span>，看看接下来会发生什么。</p>
  </>
}

export function Heading(props: { turn: number; time?: string; busy: boolean; onFork: (turn: number) => void }) {
  const title = () => props.turn ? '第 ' + props.turn + ' 回合' : '开场'
  return <h3 class="turn-meta" aria-label={title()}>
    <span>{title()}</span>
    <Show when={props.time}>{value =>
      <time datetime={value()} title={value()}>{formatTime(value())}</time>
    }</Show>
    <button class="story-fork" aria-label={'从' + title() + '分叉'}
      disabled={props.busy} onClick={() => props.onFork(props.turn)}>从此分叉</button>
  </h3>
}

export function Jump(props: { visible: boolean; unread: number; onLatest: () => void }) {
  const label = () => props.unread ? `有 ${props.unread} 个新回合，回到最新` : '回到最新'
  return <span class="story-jump" aria-live="polite">
    <Show when={props.visible}>
      <button id="story-latest" aria-label={label()} title={label()} onClick={() => props.onLatest()}>
        {props.unread ? `新回合 ${props.unread}` : '回到最新'}
      </button>
    </Show>
  </span>
}

export function TextReader(props: {
  storyRef: (el: HTMLElement) => void
  pagesRef: (el: HTMLElement) => void
  hidden: boolean
  onScroll: () => void
  hasSession: boolean
  hasState: boolean
  notice: string
  history: HistoryPage
  before: number
  historyError: string
  canLoad: boolean
  earlierLabel: string
  busy: boolean
  onOpenSaves: (turn?: number) => void
  onReconnect: () => void
  onEarlier: () => void
}) {
  return <main id="story" ref={props.storyRef} hidden={props.hidden} onScroll={() => props.onScroll()} aria-label="故事正文" tabindex="0">
    <article id="pages" ref={props.pagesRef}>
      <Show when={!props.hasSession}>
        <div class="intro"><img src="/192.png" alt=""/><h3>NEKOS</h3>
          <p role="status">{props.hasState ? '从一段新的故事开始，或接着上次阅读。' : props.notice || '正在连接…'}</p>
          <Show when={props.hasState}><Button variant="primary" onClick={() => props.onOpenSaves()}>选择场景或存档</Button></Show>
          <Show when={!props.hasState && props.notice}>
            <Button id="story-connect" onClick={() => props.onReconnect()}>重新连接</Button>
          </Show>
        </div>
      </Show>
      <Show when={props.hasSession && !props.history.opening && !props.history.turns.length}>
        <div class="story-empty"><Empty/></div>
      </Show>
      <Show when={props.history.turns.length && !props.history.opening}>
        <div class="story-history">
          <Show when={props.before} fallback={<small>已到开场</small>}>
            <Show when={props.historyError}><small role="alert">{props.historyError}</small></Show>
            <Button id="story-earlier" aria-live="polite" disabled={!props.canLoad} onClick={() => props.onEarlier()}>{props.earlierLabel}</Button>
          </Show>
        </div>
      </Show>
      <Show when={props.history.opening} keyed>{opening =>
        <section class="story-turn opening" data-turn="0" id="turn-0">
          <Heading turn={0} busy={props.busy} onFork={props.onOpenSaves}/>
          <Transcript turn={0} body={opening}/>
        </section>
      }</Show>
      <For each={props.history.turns}>{row =>
        <section class="story-turn" data-turn={row.turn} id={'turn-' + row.turn}>
          <Heading turn={row.turn} time={row.time} busy={props.busy} onFork={props.onOpenSaves}/>
          <Transcript turn={row.turn} input={row.input} body={row.body}/>
        </section>
      }</For>
    </article>
  </main>
}
