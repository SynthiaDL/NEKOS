import { onCleanup, onMount, type JSX } from 'solid-js'

type Props = {
  id: string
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
  let body!: HTMLDivElement
  let content!: HTMLDivElement
  let heading!: HTMLElement
  let pressedOutside = false

  function updateOverflow() {
    body.toggleAttribute('data-more', body.scrollHeight - body.scrollTop > body.clientHeight + 1)
  }

  function show(position: 'start' | 'end') {
    pressedOutside = false
    if (!dialog.open) dialog.showModal()
    // Changing pages hides the old trigger without reopening the native dialog.
    // Move focus to a stable title without summoning the on-screen keyboard.
    if (position === 'start') heading.focus({preventScroll: true})
    body.scrollTop = position === 'end' ? body.scrollHeight : 0
    updateOverflow()
  }

  function outside(event: MouseEvent) {
    if (event.target !== dialog) return false
    const box = dialog.getBoundingClientRect()
    return event.clientX < box.left || event.clientX >= box.right ||
      event.clientY < box.top || event.clientY >= box.bottom
  }

  function View(props: Props) {
    onMount(() => {
      // The scrollport can stay the same size while a query adds more rows.
      const observer = new ResizeObserver(updateOverflow)
      observer.observe(body)
      observer.observe(content)
      onCleanup(() => observer.disconnect())
    })
    return <dialog id={props.id} class="reader-dialog" ref={dialog} aria-label={props.title}
      onPointerDown={event => { pressedOutside = outside(event) }}
      onPointerCancel={() => { pressedOutside = false }}
      onClick={event => {
        if (pressedOutside && outside(event)) dialog.close()
        pressedOutside = false
      }}
      onClose={() => { if (!dialog.open) props.onClose() }}>
      <header>
        <button class="dialog-back" hidden={!props.onBack} onClick={() => props.onBack?.()}>
          <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M10 3 5 8l5 5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>
          </svg>返回
        </button>
        <strong ref={heading} role="heading" aria-level="2" tabindex="-1">{props.title}</strong>
        {props.actions}
        <button class="dialog-close" aria-label="关闭" data-action="close" onClick={() => dialog.close()}>×</button>
      </header>
      <div class="dialog-status">{props.status}</div>
      <div class="dialog-body" ref={body} onScroll={updateOverflow}>
        <div class="dialog-content" ref={content}>{props.children}</div>
      </div>
    </dialog>
  }
  return { View, show, close: () => dialog.close(), isOpen: () => dialog.open }
}
