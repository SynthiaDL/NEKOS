import { mountAdv, type Options } from './view.tsx'
import { replayPages } from './pages.ts'
import type { HistoryPage } from '../boundary.ts'

export { replayPages }

export function mountReplay(root: HTMLElement, history: HistoryPage, title: string,
  start: {id?: string, previous: boolean, turn?: number}, options: Options) {
  const pages = replayPages(history)
  if (!pages.length) return null
  const saved = pages.findIndex(p => start.turn == null ? p.id === start.id : p.turn === start.turn)
  const initialIndex = saved >= 0
    ? Math.max(0, saved - (start.previous ? 1 : 0))
    : pages.findIndex(p => p.turn === pages.at(-1)!.turn)
  return mountAdv(root, { title, pages }, { ...options, initialIndex })
}
