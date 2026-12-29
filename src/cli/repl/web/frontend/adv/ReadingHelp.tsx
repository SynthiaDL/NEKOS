import { For, Show } from 'solid-js'
import styles from './ReadingHelp.module.css'

type Shortcut = {label: string, detail: string, keys?: readonly string[]}

const playback: Shortcut[] = [
  {label:'翻页', detail:'点一下补全，再点翻页。长对白可滑动或点按向下读。', keys:['空格', '→']},
  {label:'上页', detail:'返回上一页，直接显示完整对白。', keys:['←']},
  {label:'回看', detail:'点选已读段落可跳到对应页面。按 Esc 关闭回看。', keys:['L']},
  {label:'隐藏', detail:'暂停并隐藏界面。点按画面或再按 H 恢复。', keys:['H']},
  {label:'重播', detail:'从头播放本页。背景暂不可用时，可稍后重播。'},
  {label:'播放', detail:'「自动」在回合末或遇到长文时停下。「即时」一次显示整页文字，淡黑换景后的对白与跳时正文等画面亮起再显示。'}
]

const interaction: Shortcut[] = [
  {label:'回复', detail:'回复会接续最新回合。可随时回看，按 Esc 收起并保留草稿。'},
  {label:'建议', detail:'写下方向或留空生成。点选项正文直接发送，点右侧的笔先编辑。'},
  {label:'分叉', detail:'在旧页打开回看，选「从此分叉」另写，或选「最新回合」返回。'}
]

export function ShortcutList(props: {items: readonly Shortcut[]}) {
  return <dl class={styles.shortcuts}>
    <For each={props.items}>{item =>
      <div class={styles.row}>
        <dt>{item.label}</dt>
        <dd>
          <span class={styles.detail}>{item.detail}</span>
          <Show when={item.keys}>{keys =>
            <span class={styles.keys}>
              <For each={keys()}>{(key, i) => <>
                <Show when={i() > 0}>或</Show>
                <kbd>{key}</kbd>
              </>}</For>
            </span>
          }</Show>
        </dd>
      </div>
    }</For>
  </dl>
}

export function ReadingHelp(props: {interactive: boolean}) {
  return <>
    <ShortcutList items={playback}/>
    <Show when={props.interactive}><ShortcutList items={interaction}/></Show>
  </>
}
