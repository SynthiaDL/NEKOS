import type { JSX } from 'solid-js'

type Props = {
  id: string
  title: string
  onClose: () => void
  actions?: JSX.Element
  children: JSX.Element
}

// The dialog owns focus and dismissal. Only the body scrolls, so the title and
// actions remain reachable even after resizing for the on-screen keyboard.
export function createDialog() {
  let dialog!: HTMLDialogElement
  let body!: HTMLDivElement

  function show(position: 'start' | 'end') {
    if (!dialog.open) dialog.showModal()
    body.scrollTop = position === 'end' ? body.scrollHeight : 0
  }

  function View(props: Props) {
    return <dialog id={props.id} class="reader-dialog" ref={dialog} aria-label={props.title}
      onClose={() => { if (!dialog.open) props.onClose() }}>
      <header>
        <strong>{props.title}</strong>
        {props.actions}
        <button class="dialog-close" aria-label="关闭" data-action="close" onClick={() => dialog.close()}>×</button>
      </header>
      <div class="dialog-body" ref={body}>{props.children}</div>
    </dialog>
  }
  return { View, show, close: () => dialog.close(), isOpen: () => dialog.open }
}
