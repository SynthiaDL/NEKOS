import { createEffect, createSignal, For } from 'solid-js'
import type { Result } from '../protocol/boundary.ts'
import { commands } from '../protocol/commands.ts'
import { Button } from '../ui/Button.tsx'
import { ActionField, panelRead, Target, type MenuProps } from './index.tsx'
import styles from './menus.module.css'

const common = { '状态': 'state', '前情': 'context', '历史': 'history', '建议': 'options', 'ADV 演出': 'adv' }
const groups = [
  ['生成统计', { '配置': 'config', '模型会话': 'lanes', '消耗与尝试': 'attempts', '调用详情': 'attempt', '请求输入': 'attempt --input' }],
  ['剧情规划', { '规划': 'planning', '背景': 'planning background', '关系': 'planning relationships', '戏剧': 'drama', '抽选': 'drama draw', '演进': 'drama history' }],
  ['原始数据', { '规划原文': 'planning json', '戏剧原文': 'drama json', '建议原文': 'options json', '演出原文': 'adv json' }]
] as const

export function Debug(props: MenuProps) {
  const { client } = props
  let raw: HTMLDetailsElement | undefined, extra: HTMLDetailsElement | undefined, heading!: HTMLHeadingElement
  const [query, setQuery] = createSignal(commands.debug('state'))
  const [selection, select] = createSignal('状态')
  const [result, setResult] = createSignal<Result>()
  let manual = false
  const request = panelRead(client, () => {
    setQuery(commands.debug('state'))
    select('状态')
    setResult(undefined)
    if (raw) raw.open = false
    if (extra) extra.open = false
    manual = false
  }, async current => {
    const response = await client.execute(query(), true)
    if (!current()) return
    setResult(response)
  })
  createEffect(result, response => {
    if (!manual || !response) return
    heading.focus({ preventScroll: true })
    heading.scrollIntoView({ block: 'start' })
  })
  function inspect(name: string, command: string) {
    if (client.busy() || !command.trim()) return
    manual = true
    if (raw) raw.open = false
    setQuery(command)
    select(name)
    setResult(undefined)
    request.reload()
  }
  function Views(p: { items: Record<string, string> }) {
    return <div class={styles.choices}>
      <For each={Object.entries(p.items)}>{([label, cmd]) =>
        <Button size="sm" aria-pressed={label === selection() ? 'true' : 'false'} disabled={client.busy()}
          onClick={() => inspect(label, commands.debug(cmd))}>{label}</Button>
      }</For>
    </div>
  }
  return <section id="debug">
    <Target client={client}/>
    <div id="views">
      <Views items={common}/>
      <details class={styles.debugMore} id="debug-more" ref={extra}>
        <summary>更多视图和只读命令</summary>
        <For each={groups}>{([group, items]) => <>
          <h3>{group}</h3><Views items={items}/>
        </>}</For>
        <ActionField id="query" label="只读调试命令" code value={query()} setValue={setQuery}
          buttonId="inspect" action="查询" disabled={client.busy() || !query().trim()}
          submit={() => inspect('自定义查询', query())}/>
      </details>
    </div>
    <request.Status/>
    <div hidden={!result()} class={styles.debugOutput}>
      <h3 tabindex="-1" ref={heading} role="status">{selection()} · 查询结果</h3>
      <pre id="summary">{result()?.notice ?? (result()?.raw ? '已读取调试数据，展开查看。' : result()?.text || '暂无数据。')}</pre>
      <details id="details" ref={raw} hidden={!result()?.raw}>
        <summary>展开原始数据</summary><pre id="raw">{result()?.raw ? result()?.text : ''}</pre>
      </details>
    </div>
  </section>
}
