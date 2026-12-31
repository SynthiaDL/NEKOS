import { createEffect, createSignal, flush, For, Match, onFlush, onSettled, Show, Switch } from 'solid-js'
import { HistoryEntry, HistoryHeading } from '../adv/History.tsx'
import { ReadingHelp } from '../adv/ReadingHelp.tsx'
import { createDialog } from '../ui/Dialog.tsx'
import { SaveCard } from '../menus/saves.tsx'
import { Button, IconButton } from '../ui/Button.tsx'
import { Choices, StageChoices } from '../choices.tsx'
import { ConfirmationView } from '../ui/Confirmation.tsx'
import { Field, Select, TextArea } from '../ui/Field.tsx'
import { MenuList, titles } from '../menus/home.tsx'
import { StatusBar } from '../ui/StatusBar.tsx'
import { Theme } from '../ui/Theme.tsx'
import styles from './preview.module.css'

export const examples = {
  menu: '菜单', help: '阅读帮助', log: '故事回看',
  choices: '建议', saves: '存档', fields: '基础控件'
}
export type Example = keyof typeof examples
type Props = {
  example: Example
  theme: 'adv' | 'light' | 'dark'
  state: 'ready' | 'busy' | 'error'
  long: boolean
}

const paragraph = '巷子里飘来烤面包的香气。对街的小店刚刚挂出一块木牌，写着「今天的第一炉面包，趁热尝尝吧」。'
const suggestions = [
  {input: '先泡壶茶吧。你想喝哪一种？', note: null},
  {input: '要不要去巷口看看新开的面包店？', note: '离开店里，换个地方聊聊。'},
  {input: '[把窗边的位置整理好，给她拉开椅子。]', note: null},
]

function History(props: {long: boolean}) {
  const [current, choose] = createSignal(3)
  return <For each={Array.from({length: props.long ? 8 : 1}, (_, i) => i)}>{n =>
    <section>
      <HistoryHeading title={'第 ' + (n + 1) + ' 回合'} time={'2026-09-03T14:0' + n + ':00+09:00'}/>
      <HistoryEntry index={n*4} kind="input" speaker="澄" text="下午好，还是坐窗边吗？"
        current={current() === n*4} onSelect={choose}/>
      <HistoryEntry index={n*4+1} kind="narration" text={props.long ? paragraph : '门上的风铃响了。'}
        current={current() === n*4+1} onSelect={choose}/>
      <HistoryEntry index={n*4+2} kind="action" text="把窗户推开一条缝。"
        current={current() === n*4+2} onSelect={choose}/>
      <HistoryEntry index={n*4+3} kind="speech" speaker="小遥" text="好啊，今天的风很舒服。"
        current={current() === n*4+3} onSelect={choose}/>
    </section>
  }</For>
}

function Saves(props: {long: boolean; busy: boolean}) {
  const [current, choose] = createSignal(0)
  return <div class={styles.saves}>
    <For each={Array.from({length: props.long ? 12 : 2}, (_, i) => i)}>{i =>
      <SaveCard save={{
        id: 'demo-' + String(99990000 + i), player: '澄', count: i + 2,
        time: '2026-09-03T14:' + String(i + 10) + ':00+09:00',
        scene: i === 0 ? '雨后的街角' : '窗边的约定',
        parent: i === 0 ? null : 'demo-99990000', forkTurn: i === 0 ? null : 2
      }} current={i === current()} busy={props.busy} onLoad={() => choose(i)}/>
    }</For>
  </div>
}

function Fields(props: {long: boolean; busy: boolean; notify: (text: string) => void}) {
  const [draft, edit] = createSignal(() => props.long ? paragraph.repeat(6) : '下午好，还是坐窗边吗？')
  return <div class={styles.fields}>
    <label>角色名<Field placeholder="输入姓名" disabled={props.busy}/></label>
    <label>打字速度<Select disabled={props.busy}><option>标准</option><option>即时</option></Select></label>
    <label>回复<TextArea rows={2} disabled={props.busy} value={draft()} placeholder="写下台词或动作"
      onInput={event => edit(event.currentTarget.value)}/></label>
    <div class={styles.tools}>
      <Button variant="primary" disabled={props.busy || !draft().trim()} onClick={() => props.notify('已模拟发送')}>发送</Button>
      <Button onClick={() => edit('下午好。')} disabled={props.busy}>填入示例</Button>
      <Button variant="danger" disabled={props.busy} onClick={() => edit('')}>清空</Button>
      <IconButton icon="settings" disabled={props.busy} aria-label="设置" onClick={() => props.notify('已点击设置')}/>
      <Button disabled>暂不可用</Button>
    </div>
  </div>
}

export function Sample(props: Props) {
  const panel = createDialog()
  const stage = () => props.theme === 'adv'
  const theme = () => stage() ? 'adv' : 'text'
  const [busy, setBusy] = createSignal(() => props.state === 'busy')
  const [error, setError] = createSignal(() => props.state === 'error')
  const [notice, notify] = createSignal('')
  const [hint, setHint] = createSignal('')
  const [choosing, setChoosing] = createSignal(true)
  const [editing, setEditing] = createSignal<string>()
  const stageChoices = () => stage() && props.example === 'choices' && !editing()
  const [closed, setClosed] = createSignal(false)
  const items = () => props.long ? suggestions.map(s => ({input: s.input + '\n' + paragraph, note: s.note})) : suggestions
  function show() {
    setClosed(false)
    flush()
    if (stageChoices()) {
      if (panel.isOpen()) panel.close()
    } else {
      panel.show('start')
    }
  }
  function endEdit(result: string) {
    setEditing(undefined)
    notify(result)
    show()
  }
  createEffect(() => !closed() && !stageChoices(), openPanel => {
    if (!openPanel) {
      if (panel.isOpen()) panel.close()
      return
    }
    onFlush(() => {
      if (!closed() && !stageChoices() && !panel.isOpen() && panel.scrollElement().isConnected) panel.show('start')
    })
  })
  onSettled(() => {
    document.body.classList.toggle('reading-adv', stage())
    queueMicrotask(() => { if (!stageChoices() && panel.scrollElement().isConnected) show() })
  })
  const status = () => <StatusBar modal notice={error() ? '示例加载失败，请重试。' : notice()} kind={error() ? 'error' : 'info'}
    phase={busy() ? '正在准备示例' : undefined} seconds={busy() ? 3 : undefined}
    onCancel={busy() ? () => setBusy(false) : undefined} onDismiss={() => {setError(false); notify('')}}/>
  return <Theme class={styles.sample} theme={theme()} scheme={props.theme === 'light' ? 'light' : 'dark'}>
    <Show when={closed()}><Button variant="primary" onClick={show}>重新打开</Button></Show>
    <Show when={!closed() && stageChoices()}>
      <StageChoices choosing={choosing()} player="澄" items={items()} busy={busy()} locked={busy()} active={busy()}
        hint={hint()} onHint={setHint} onSuggest={() => {setChoosing(true); notify('已模拟生成')}}
        onEdit={n => {setEditing(items()[n-1].input); show()}} onSend={n => notify('已模拟发送第 ' + n + ' 条')}
        onRefresh={() => notify('已模拟刷新')} onToggle={() => setChoosing(!choosing())}
        onReply={() => setClosed(true)} onClose={() => setClosed(true)} status={status()}/>
    </Show>
    <panel.View id="panel" theme={theme()} title={editing() ? '编辑建议' : examples[props.example]}
      onClose={() => { if (!stageChoices()) setClosed(true) }}
      size={props.example === 'log' ? 'wide' : props.example === 'menu' ? 'menu' : 'normal'}
      status={<Show when={!closed() && !stageChoices()}>{status()}</Show>}>
      <Show when={!closed() && !stageChoices()}>
        <Switch>
          <Match when={editing()}>{input =>
            <ConfirmationView disabled={busy()} onCancel={() => endEdit('')} value={{
              title: '编辑建议', message: '预览中已有一份草稿。', preview: input(), accept: '替换草稿',
              action: () => endEdit('已模拟替换'), append: () => endEdit('已模拟追加')
            }}/>
          }</Match>
          <Match when={props.example === 'menu'}>
            <MenuList adv={stage()} selected open={id => notify('已选择「' + titles[id] + '」')}/>
          </Match>
          <Match when={props.example === 'help'}><ReadingHelp interactive/></Match>
          <Match when={props.example === 'log'}><History long={props.long}/></Match>
          <Match when={props.example === 'choices'}>
            <Choices stage={false} choosing={false} player="澄"
              items={items()} busy={busy()} active={busy()} hint={hint()} onHint={setHint}
              onSuggest={() => {setChoosing(true); notify('已模拟生成')}}
              onEdit={n => {setEditing(items()[n-1].input); show()}} onSend={n => notify('已模拟发送第 ' + n + ' 条')}/>
          </Match>
          <Match when={props.example === 'saves'}><Saves long={props.long} busy={busy()}/></Match>
          <Match when={props.example === 'fields'}><Fields long={props.long} busy={busy()} notify={notify}/></Match>
        </Switch>
      </Show>
    </panel.View>
  </Theme>
}
