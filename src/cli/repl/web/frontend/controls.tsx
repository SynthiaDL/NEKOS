import { For, Show } from 'solid-js'
import type { Result } from './boundary.ts'
import type { createClient } from './client.ts'

type Client = ReturnType<typeof createClient>
export const titles = {
  home: '菜单', ideas: '建议', saves: '存档', player: '角色', settings: '设置',
  guide: '玩法与快捷键', debug: '调试 · 含剧透', result: '命令结果', confirm: '确认操作'
}
export type Menu = keyof typeof titles

const icons = {
  saves: 'M4 5a2 2 0 0 1 2-2h12v18H6a2 2 0 0 1-2-2V5ZM4 17h14M9 3v8l2.5-2 2.5 2V3',
  ideas: 'M10 3c0 6-3 9-8 9 5 0 8 3 8 9 0-6 3-9 8-9-5 0-8-3-8-9ZM19 2v6m-3-3h6',
  player: 'M16.5 8a4.5 4.5 0 1 1-9 0 4.5 4.5 0 0 1 9 0ZM4 21c0-4 3-6 8-6s8 2 8 6',
  settings: 'M3 7h4m5 0h9M3 17h9m5 0h4M12 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Zm5 10a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Z',
  guide: 'M21 12A9 9 0 1 1 3 12a9 9 0 0 1 18 0ZM9 9a3 3 0 1 1 4.3 2.7C12 12.3 12 13 12 14m0 3v.1',
  debug: 'm7 7-5 5 5 5M17 7l5 5-5 5m-3-13-4 16',
  send: 'M12 20V4m-7 7 7-7 7 7'
}
export function Icon(props: {name: keyof typeof icons}) {
  return <svg viewBox="0 0 24 24" aria-hidden="true" width="20" height="20" fill="none"
    stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
    <path d={icons[props.name]}/>
  </svg>
}

export function Home(props: { selected: boolean; adv: boolean; open: (id: Menu) => void }) {
  function Item(item: {id: Exclude<keyof typeof icons,'send'>}) {
    return <button data-page={item.id} onClick={() => props.open(item.id)}>
      <Icon name={item.id}/>{titles[item.id]}
    </button>
  }
  return <>
    <Show when={props.adv}><Item id="ideas"/><Item id="saves"/></Show>
    <Show when={props.selected}><Item id="player"/></Show>
    <Item id="settings"/><Item id="guide"/>
    <Show when={props.selected}><Item id="debug"/></Show>
  </>
}

export function Status(props: {client: Client; modal: boolean}) {
  const c = props.client
  const reconnect = () => !c.online() || c.confirming()
  const phase = () => c.cancelling() ? '正在取消，等待最终结果' : c.active()?.phase
  return <div id={props.modal ? 'panel-status' : 'status'}>
    <div id={props.modal ? 'warning' : 'notice'} data-kind={c.noticeKind()}
      hidden={!c.state() || !c.notice()} role={c.noticeKind() === 'error' ? 'alert' : 'status'}>
      <span>{c.notice()}</span>
      <Show when={reconnect()} fallback={
        <button id="dismiss" aria-label="关闭提示" onClick={() => c.warn('')}>×</button>
      }>
        <button class="reconnect" onClick={() => void c.reconnect()}>重新同步</button>
      </Show>
    </div>
    <div id="progress" hidden={!c.active()}>
      <span id="phase"><span role="status">{c.online() ? phase() : '连接中断，主机可能仍在生成'}</span>
        <Show when={c.online()}> · {c.seconds()} 秒</Show>
      </span>
      <button id="cancel" hidden={!c.active()?.cancel || c.cancelling()} disabled={!c.online()}
        onClick={() => void c.cancel()}>取消</button>
    </div>
  </div>
}

export function Guide(props: {client: Client; run: (input: string) => Promise<void>}) {
  return <>
    <h3>写下你的下一句</h3>
    <p>直接写台词，例如「早安！」。动作可以单独写一段，用方括号括起来，例如「[轻轻推开门]」。点「旁观一轮」会保留草稿，让角色自己继续。</p>
    <p><kbd>Enter</kbd> 换行，<kbd>Ctrl</kbd> 或 <kbd>⌘</kbd> 加 <kbd>Enter</kbd> 发送。建议方向也可用这个组合键提交。</p>
    <h3>横屏逐页阅读</h3>
    <p>点舞台先补全，再翻页。自动播放会在本回合结束时停下。回复会接续最新进度。要改写旧剧情，请从要保留的最后一个回合分叉。</p>
    <p>舞台获得焦点后，按空格或 → 推进，← 返回，H 隐藏或恢复界面，L 回看，Esc 收起回复。</p>
    <h3>草稿与存档</h3>
    <p>未发送的台词和建议方向按存档保留在本页。刷新、关闭或解除配对前，请先复制需要保留的文字。断线后主机仍会继续生成。</p>
    <h3>网页命令</h3>
    <p>英文冒号开头的内容会作为命令执行。台词本身以冒号开头时，请连写两个冒号。</p>
    <button disabled={props.client.busy()} onClick={() => void props.run(':help')}>查看命令表</button>
  </>
}

export function CommandHelp(props: {groups: NonNullable<Result['help']>}) {
  return <>
    <p class="help-intro">在输入框里使用命令，示例中的编号可以替换。</p>
    <For each={props.groups}>{group =>
      <section class="command-group">
        <h3>{group.title}</h3>
        <dl>
          <For each={group.entries}>{entry =>
            <div><dt><code>{entry.command}</code></dt><dd>{entry.description}</dd></div>
          }</For>
        </dl>
      </section>
    }</For>
  </>
}
