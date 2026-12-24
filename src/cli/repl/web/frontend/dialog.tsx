import { flush } from 'solid-js'
import type { JSX } from '@solidjs/web'
import { Button, IconButton } from './ui/Button.tsx'
import { Icon } from './ui/Icon.tsx'
import { createScrollArea } from './ui/ScrollArea.tsx'
import type { ReaderTheme } from './ui/Theme.tsx'
import './ui/tokens.css'
import styles from './ui/Dialog.module.css'

type Props = {
  id: string
  theme: ReaderTheme
  size?: 'normal' | 'wide' | 'menu'
  variant?: 'panel' | 'choices'
  title: string
  onClose: () => void
  onBack?: () => void
  status?: JSX.Element
  actions?: JSX.Element
  children: JSX.Element
}

// The dialog owns focus and dismissal. Only the body scrolls, so the title and
// actions remain reachable even after resizing for the on-screen keyboard.
export function createDialog() {
  let dialog!: HTMLDialogElement
  const scroll = createScrollArea()
  let heading!: HTMLElement
  let pressedOutside = false

  function show(position: 'start' | 'end') {
    // The caller just changed pages. Native focus and scrolling need the new DOM.
    flush()
    pressedOutside = false
    if (!dialog.open) dialog.showModal()
    // Changing pages hides the old trigger without reopening the native dialog.
    // Move focus to a stable title without summoning the on-screen keyboard.
    if (position === 'start') heading.focus({preventScroll: true})
    scroll.reset(position)
  }

  function outside(event: MouseEvent) {
    if (event.target !== dialog) return false
    const box = dialog.getBoundingClientRect()
    return event.clientX < box.left || event.clientX >= box.right ||
      event.clientY < box.top || event.clientY >= box.bottom
  }

  function View(props: Props) {
    return <dialog id={props.id} class={styles.panel} ref={dialog} aria-label={props.title}
      data-theme={props.theme} data-size={props.size ?? 'normal'} data-variant={props.variant ?? 'panel'}
      onPointerDown={event => { pressedOutside = outside(event) }}
      onPointerCancel={() => { pressedOutside = false }}
      onClick={event => {
        if (pressedOutside && outside(event)) dialog.close()
        pressedOutside = false
      }}
      onClose={() => { if (!dialog.open) props.onClose() }}>
      <header class={styles.header}>
        <Button class={styles.back} data-action="return" variant="quiet" hidden={!props.onBack} onClick={() => props.onBack?.()}>
          <Icon name="back"/>返回
        </Button>
        <strong class={styles.title} ref={heading} role="heading" aria-level="2" tabindex="-1">{props.title}</strong>
        {props.actions}
        <IconButton class={styles.close} icon="close" aria-label="关闭" data-action="close" onClick={() => dialog.close()}/>
      </header>
      <div class={styles.status}>{props.status}</div>
      <scroll.View class={styles.body}>{props.children}</scroll.View>
    </dialog>
  }
  return { View, show, close: () => dialog.close(), isOpen: () => dialog.open, scrollElement: scroll.element }
}
