// Match the command parser's shell quoting, including embedded apostrophes.
export function quote(value: string) {
  return "'" + value.replaceAll("'", "'\\''") + "'"
}

export function shortcut(event: KeyboardEvent, submit: () => void) {
  if (event.key !== 'Enter' || event.isComposing || (!event.ctrlKey && !event.metaKey)) return
  event.preventDefault()
  if (!event.repeat) submit()
}
