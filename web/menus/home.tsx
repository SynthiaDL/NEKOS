import { Show } from 'solid-js'
import { Button } from '../ui/Button.tsx'
import { Icon, type IconName } from '../ui/Icon.tsx'
import styles from './home.module.css'

export const titles = {
  home: '菜单', ideas: '建议', saves: '存档', player: '角色', settings: '设置',
  guide: '玩法与快捷键', debug: '调试 · 含剧透', result: '命令结果', confirm: '确认操作'
}
export type Menu = keyof typeof titles

export function MenuList(props: { selected: boolean; adv: boolean; open: (id: Menu) => void }) {
  function Item({ id }: { id: (IconName & Menu) | 'ideas' }) {
    return <Button class={styles.item} variant={props.adv ? 'quiet' : 'outline'}
      data-page={id} onClick={() => props.open(id)}>
      <Show when={!props.adv && id !== 'ideas' && id}>{name => <Icon name={name()}/>}</Show>
      <span>{titles[id]}</span>
    </Button>
  }
  return <nav class={[styles.list, props.adv ? styles.stage : styles.text]} aria-label="菜单">
    <Show when={props.adv}><Item id="ideas"/><Item id="saves"/></Show>
    <Show when={props.selected}><Item id="player"/></Show>
    <Item id="settings"/><Item id="guide"/>
    <Show when={props.selected}><Item id="debug"/></Show>
  </nav>
}
