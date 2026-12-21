import { isDeepStrictEqual as equal } from 'node:util'
import { isPlainObject, requireNonEmptyString as text, resolveSafeRelativePath } from '../contracts/manifest-boundary.ts'
import type { Cell } from '../contracts/spec.ts'
import { readJson } from '../shared/files.ts'
import type { Behavior, Camera, DesignBrief, DesignChoice } from './types.ts'

export function authorizedCamera(value: unknown, cameras: Camera[]) {
  const selected = cameras.find((camera) => camera === value)
  if (!selected) throw new Error('未获授权的设计镜头')
  return selected
}

// Every behavior sharing a cell must permit its camera.
export function cellAssignment(cell: Cell, behaviors: Behavior[]) {
  const active = behaviors.filter((b) => b.cells.includes(cell.id))
  if (!active.length) throw new Error('未指定行为的设计格 ' + cell.id)
  const cameras = active[0].cameras.filter((c) => active.every((b) => b.cameras.includes(c)))
  if (!cameras.length) throw new Error('共享格没有共同镜头 ' + cell.id)
  const supplied = active.flatMap((b) => b.candidates)
  for (const candidate of supplied) authorizedCamera(candidate.camera, cameras)
  const requests = active.map(({ id, intent, usage }) => ({ id, intent, usage }))
  return { cameras, supplied, requests }
}

export function readDesignChoices(root: string, brief: DesignBrief): ReadonlyMap<string, DesignChoice> {
  const raw = readJson(resolveSafeRelativePath(root, 'choices.json', '选稿清单').absolute)
  if (!Array.isArray(raw)) throw new Error('缺少设计稿决策')
  const pending = new Map(brief.spec.cells.map((cell) => [cell.id, cell]))
  const choices = new Map<string, DesignChoice>()
  for (const row of raw) {
    if (!isPlainObject(row) || !equal(Object.keys(row).sort(), ['camera', 'cell', 'preserve']))
      throw new Error('设计交接字段无效')
    const cell = text(row.cell, '获选格')
    const target = pending.get(cell)
    if (!target || row.cell !== cell) throw new Error('重复或未知的获选格 ' + cell)
    pending.delete(cell)
    const camera = authorizedCamera(row.camera, cellAssignment(target, brief.behaviors).cameras)
    if (!Array.isArray(row.preserve) || !row.preserve.length) throw new Error('缺少设计保留依据 ' + cell)
    const preserve = row.preserve.map((item) => {
      const value = text(item, '设计保留依据')
      if (item !== value) throw new Error('设计保留依据含首尾空格 ' + cell)
      return value
    })
    if (new Set(preserve).size !== preserve.length) throw new Error('设计保留依据重复 ' + cell)
    choices.set(cell, { cell, camera, preserve })
  }
  if (pending.size) throw new Error('设计稿未覆盖全部格 ' + [...pending.keys()].join(','))
  return choices
}
