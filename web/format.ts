// Keep the story's local date and clock, regardless of the browser's time zone.
export function storyTimeParts(value: string) {
  const parts = /^\d{4}-(\d\d)-(\d\d)T(\d\d:\d\d)(?::\d\d(?:\.\d+)?)?(?:Z|[+-]\d\d:\d\d)$/.exec(value)
  return parts ? {date: `${Number(parts[1])} 月 ${Number(parts[2])} 日`, clock: parts[3]} : null
}

export function formatTime(value: string) {
  const parts = storyTimeParts(value)
  return parts ? `${parts.date} ${parts.clock}` : value
}

// User input is literal except for a whole action paragraph. Leave embedded,
// adjacent and incomplete bracket pairs (including links) intact.
export function playerAction(line: string): string | null {
  const action = /^\[([^\[\]]+)\]$/u.exec(line.trim())?.[1]
  return action?.trim() ? action : null
}

// Only recognize the existing narrative grammar. Player input is handled separately.
export function dialogue(line: string) {
  const match = /^([^：*\[\]\n]{1,64})：(\*[^*]+\*.+)$/u.exec(line)
  const speaker = match?.[1].trim() || null
  return {speaker, text: speaker && match ? match[2] : line}
}

export function lineParts(line: string) {
  const title = /^###\s*时间[：:]\s*(.+)$/.exec(line)
  if (title) {
    const text = formatTime(title[1])
    if (text !== title[1]) return {time: title[1], text}
  }
  if (line.startsWith('[') && line.endsWith(']') && line.slice(1, -1).trim()) {
    return {narration: true, text: line.slice(1, -1)}
  }
  const {speaker, text} = dialogue(line)
  const motion = /^\*([^*\n]+)\*(.*)$/u.exec(text)
  return {speaker, action: motion?.[1], text: motion ? motion[2] : text}
}

export function formatLine(line: string) {
  const {speaker, action, text} = lineParts(line)
  return (speaker ? speaker + '：' : '') + (action ? '（' + action + '）' : '') + text
}
