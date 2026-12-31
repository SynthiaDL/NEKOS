export function shortcut(event: KeyboardEvent, submit: () => void) {
  if (event.key !== 'Enter' || event.isComposing || (!event.ctrlKey && !event.metaKey)) return
  event.preventDefault()
  if (!event.repeat) submit()
}
