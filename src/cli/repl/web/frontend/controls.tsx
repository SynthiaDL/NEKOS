import { For } from 'solid-js'
import { Button } from './ui/Button.tsx'
import { StatusBar } from './ui/StatusBar.tsx'
import type { ReaderTheme } from './ui/Theme.tsx'
import styles from './controls.module.css'
import type { Result } from './boundary.ts'
import type { createClient } from './client.ts'

type Client = ReturnType<typeof createClient>

export function Status(props: {client: Client; modal: boolean; theme?: ReaderTheme}) {
  const c = props.client
  const reconnect = () => !c.online() || c.confirming()
  const phase = () => !c.active() ? undefined : !c.online() ? '连接中断，主机可能仍在生成' :
    c.cancelling() ? '正在取消，等待最终结果' : c.active()?.phase
  return <StatusBar modal={props.modal} theme={props.theme} notice={c.state() ? c.notice() : undefined} kind={c.noticeKind()}
    phase={phase()} seconds={c.online() ? c.seconds() : undefined} onDismiss={() => c.warn('')}
    onCancel={c.active()?.cancel && !c.cancelling() ? () => void c.cancel() : undefined} cancelDisabled={!c.online()}
    onReconnect={reconnect() ? () => void c.reconnect() : undefined}/>
}

export function Guide(props: {notice: string; client: Client; run: (input: string) => Promise<void>}) {
  return <div class={styles.guide}>
    <h3>作品说明</h3>
    <p id="content-notice">{props.notice}</p>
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
    <Button disabled={props.client.busy()} onClick={() => void props.run(':help')}>查看命令表</Button>
  </div>
}

export function CommandHelp(props: {groups: NonNullable<Result['help']>}) {
  return <>
    <p class={styles.intro}>在输入框里使用命令，示例中的编号可以替换。</p>
    <For each={props.groups}>{group =>
      <section class={styles.group} data-command-group="">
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
