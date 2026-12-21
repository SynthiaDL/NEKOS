export function pageId(turn: number, kind: 'input' | 'body', index: number) {
  return kind === 'input' ? turn + '-input-' + index : turn + '-' + index
}

// Unrecognized lines stay visible as prose. A bracketed narration can span
// several paragraphs, so split only at its closing bracket.
export function paragraphs(text: string) {
  const parts = []
  let block = []
  for (const line of text.split(/\r?\n/)) {
    if (block.length || line.trimStart().startsWith('[')) {
      block.push(line)
      if (line.trimEnd().endsWith(']')) {
        parts.push(block.join('\n'))
        block = []
      }
    } else if (line.trim()) parts.push(line)
  }
  if (block.length) parts.push(block.join('\n'))
  return parts
}
