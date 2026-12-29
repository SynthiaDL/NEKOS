import { matchesTransition, type Transition } from '../src/cli/repl/web/frontend/adv/background.ts'

export function requirePng(bytes: Buffer) {
  if (!bytes.subarray(0,8).equals(Buffer.from('89504e470d0a1a0a','hex'))) throw new Error('无效的 PNG')
}

// Bind a sparse, one-based list of camera changes to one turn of a replay.
// The caller owns the previous page, so a fork can start at any saved boundary.
export type BackgroundChange = { page: number; background: string; transition: Transition }

export function bindBackgrounds<T>(catalog: Iterable<string>, start: string, pages: readonly T[], changes: readonly BackgroundChange[]) {
  const ids = new Set(catalog)
  if (!ids.has(start)) throw new Error('未知的起始背景')
  if (!Array.isArray(pages) || !pages.length || !Array.isArray(changes)) {
    throw new Error('背景管线需要页面和切换列表')
  }
  let previous = 0
  let scene = start
  const offsets = new Map<number, BackgroundChange>()
  for (const change of changes) {
    const { page, background, transition } = change
    if (!Number.isSafeInteger(page) || page <= previous || page > pages.length) {
      throw new Error('换景页码越界、重复或乱序')
    }
    if (!ids.has(background) || transition == null || !matchesTransition(transition, scene, background)) {
      throw new Error('目标背景或转场无效')
    }
    offsets.set(page, change)
    previous = page
    scene = background
  }
  let current = start
  const required = new Set<string>()
  const frames = pages.map((data, index) => {
    const change = offsets.get(index + 1)
    current = change?.background ?? current
    required.add(current)
    return { data, background: current, transition: change?.transition ?? null }
  })
  return { frames, required: [...required], end: current }
}
