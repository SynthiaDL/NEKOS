import { mountAdv, type Options } from './view.tsx'
import { HistoryNavigation } from './History.tsx'
import { createIdleSession, type IdleSession } from './idle.ts'
import { createImagePool, type ImagePool } from './images.ts'
import { replayPages } from './pages.ts'
import type { Bookmark } from './playback.ts'
import { idleBottom, portraits } from './portraits.ts'
import type { HistoryPage } from '../protocol/boundary.ts'

export { HistoryNavigation, replayPages }

export type AdvAssets = ReturnType<typeof createAdvAssets>

export function createAdvAssets(reduced: () => boolean) {
  let images: ImagePool | undefined
  let models: IdleSession | undefined

  function preloadModels() {
    models?.preload(portraits.actors.keys())
  }

  return {
    prepare(sessionId: string, assets: HistoryPage['assets']) {
      images ??= createImagePool(matchMedia('(pointer: coarse) and (hover: none)').matches, assets)
      images.select(sessionId)
      if (idleBottom && assets.portraits) {
        models ??= createIdleSession(idleBottom, reduced, undefined, images.mobile)
        preloadModels()
      }
      return { images, models }
    },
    select(sessionId: string | undefined) {
      images?.select(sessionId)
    },
    preloadImages() {
      images?.preload()
    },
    preloadModels,
    destroy() {
      models?.destroy()
      models = undefined
      images?.destroy()
      images = undefined
    },
  }
}

export function mountReplay(root: HTMLElement, history: HistoryPage, title: string,
  start: { previous: boolean; turn?: number; bookmark?: Bookmark; log?: Options['log'] }, options: Options) {
  const pages = replayPages(history)
  if (!pages.length) return null
  const saved = pages.findIndex(p => start.turn == null ? p.id === start.bookmark?.id : p.turn === start.turn)
  const initialIndex = saved >= 0
    ? Math.max(0, saved - (start.previous ? 1 : 0))
    : pages.findIndex(p => p.turn === pages.at(-1)!.turn)
  return mountAdv(root, { title, pages }, {
    ...options, initialIndex, bookmark: start.bookmark,
    initialSettled: start.previous && saved > 0, log: start.log
  })
}
