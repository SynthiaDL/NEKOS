import type { Page } from './story.ts'
import { pageId, paragraphs } from './paragraphs.ts'
import { dialogue } from '../format.ts'

// Only an explicit name in this saved line identifies its speaker. The current
// session character may have changed since the turn was committed.
function inputLine(line: string) {
  const named = /^\s*([\p{L}][\p{L}\p{M}\p{N}·・.'’ -]{0,63}?)\s*[：:]\s*(\S.*)$/u.exec(line)
  if (named && !named[2].startsWith('//')) return { speaker: named[1], text: named[2] }
  return { speaker: null, text: line }
}

export function replayPages(history: {
  opening?: string | null
  openingBackground?: string | null
  turns: readonly {turn: number, input: string, body: string, backgrounds?: readonly (string | null)[] | null}[]
}) {
  const pages: Page[] = []
  function append(turn: number, input: string, body: string, backgrounds?: readonly (string | null)[] | null) {
    const start = pages.length
    function background() {
      return turn === 0 ? history.openingBackground ?? null : backgrounds?.[pages.length - start] ?? null
    }
    for (const [i, line] of paragraphs(input).entries()) {
      pages.push({
        id: pageId(turn, 'input', i), turn, player: '', origin: 'input', ...inputLine(line),
        silent: false, background: background(), actors: [], motion: 'cut'
      })
    }
    for (const [i, line] of paragraphs(body).entries()) {
      pages.push({
        id: pageId(turn, 'body', i), turn, player: '', origin: 'body', ...dialogue(line), silent: false,
        background: background(), actors: [], motion: 'cut'
      })
    }
  }
  if (history.opening) append(0, '', history.opening)
  for (const row of history.turns) append(row.turn, row.input, row.body, row.backgrounds)
  return pages
}
