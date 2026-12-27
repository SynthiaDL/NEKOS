import { dialogue, formatLine, lineParts, playerAction } from '../format.ts'

const segmenter = new Intl.Segmenter('zh', { granularity: 'grapheme' })

export function graphemeEnds(text: string) {
  const ends = [0]
  for (const item of segmenter.segment(text)) ends.push(item.index + item.segment.length)
  return ends
}

export type Line = {
  origin: 'input' | 'body' | undefined
  silent: boolean
  speaker: string | null
  text: string
}

// Only an explicit name in the saved line identifies its speaker. The current
// session character may have changed since the turn was committed.
export function inputLine(line: string) {
  const named = /^\s*([\p{L}][\p{L}\p{M}\p{N}·・.'’ -]{0,63}?)\s*[：:]\s*(\S.*)$/u.exec(line)
  const speech = named && !named[2].startsWith('//')
  return {origin: 'input' as const, silent: false, speaker: speech ? named[1] : null, text: speech ? named[2] : line}
}

export function bodyLine(line: string) {
  return {origin: 'body' as const, silent: false, ...dialogue(line)}
}

export function pageAction(page: Line) {
  return page.origin === 'input' && !page.speaker ? playerAction(page.text) : null
}

export function pageText(page: Line) {
  if (page.silent) return '……'
  return page.origin === 'body' ? formatLine(page.text) : pageAction(page) ?? page.text
}

// The addressable text is always the unmodified suffix of the displayed line.
// Exclude speaker labels, leading stage directions and reformatted timestamps.
export function reactionText(page: Line) {
  if (page.silent) return ''
  if (page.origin !== 'body') return pageText(page)
  return page.text.startsWith('###') ? '' : lineParts(page.text).text
}
