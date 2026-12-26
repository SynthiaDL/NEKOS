import type { Page } from './story.ts'
import { pageId, paragraphs } from './paragraphs.ts'
import { bodyLine, inputLine } from './line.ts'
import { type Direction, stageFor } from './direction.ts'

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
        id: pageId(turn, 'body', i), turn, player: '', ...bodyLine(line),
        ...scene()
      })
    }
  }
  if (history.opening) append(0, '', history.opening)
  for (const row of history.turns) append(row.turn, row.input, row.body, row.backgrounds, row.direction)
  return pages
}
