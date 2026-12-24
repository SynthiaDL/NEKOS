import type { Page } from './story.ts'
import { pageId, paragraphs } from './paragraphs.ts'
import { dialogue } from '../format.ts'
import { type Direction, stageFor } from './direction.ts'

// Only an explicit name in this saved line identifies its speaker. The current
// session character may have changed since the turn was committed.
function inputLine(line: string) {
  const named = /^\s*([\p{L}][\p{L}\p{M}\p{N}·・.'’ -]{0,63}?)\s*[：:]\s*(\S.*)$/u.exec(line)
  const speech = named && !named[2].startsWith('//')
  return {origin: 'input' as const, silent: false, speaker: speech ? named[1] : null, text: speech ? named[2] : line}
}

// No page ID, turn number, or stage assets exist until the host commits.
export function pendingLine(input: string | undefined) {
  const first = input && paragraphs(input)[0]
  return first ? inputLine(first) : undefined
}

export function replayPages(history: {
  opening?: string | null
  openingBackground?: string | null
  turns: readonly {turn: number, input: string, body: string, backgrounds?: readonly (string | null)[] | null,
    direction?: readonly Direction[] | null}[]
}) {
  const pages: Page[] = []
  function append(turn: number, input: string, body: string, backgrounds?: readonly (string | null)[] | null,
    direction?: readonly Direction[] | null) {
    const start = pages.length
    function scene() {
      const index = pages.length - start
      const background = turn === 0 ? history.openingBackground ?? null : backgrounds?.[index] ?? null
      return { background, ...stageFor(direction?.[index]) }
    }
    for (const [i, line] of paragraphs(input).entries()) {
      pages.push({
        id: pageId(turn, 'input', i), turn, player: '', ...inputLine(line),
        ...scene()
      })
    }
    for (const [i, line] of paragraphs(body).entries()) {
      pages.push({
        id: pageId(turn, 'body', i), turn, player: '', origin: 'body', ...dialogue(line), silent: false,
        ...scene()
      })
    }
  }
  if (history.opening) append(0, '', history.opening)
  for (const row of history.turns) append(row.turn, row.input, row.body, row.backgrounds, row.direction)
  return pages
}
