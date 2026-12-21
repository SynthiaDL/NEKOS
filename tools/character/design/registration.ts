import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import { isPlainObject, resolveSafeRelativePath, validateRect } from '../contracts/manifest-boundary.ts'
import type { ActorSpec } from '../contracts/spec.ts'
import { project } from '../image/matte.ts'
import { decodePng } from '../image/png.ts'
import { checkXcfHeader } from '../image/xcf.ts'
import { readJson } from '../shared/files.ts'

export function edition(root: string, id: string) {
  const png = resolveSafeRelativePath(root, 'originals/' + id + '.png', '精修输入', {
    allowedExtensions: ['.png'],
  }).absolute
  const relative = 'authors/' + id + '.xcf'
  const xcf = fs.lstatSync(path.join(root, relative), { throwIfNoEntry: false })
    ? resolveSafeRelativePath(root, relative, '精修母版', { allowedExtensions: ['.xcf'] }).absolute
    : undefined
  if (xcf) checkXcfHeader(xcf, id + ' 精修母版')
  return { png, xcf }
}

// Verify every registration against the native drawing, even when a
// comparison only needs a subset of the originals.
export function microInputs(root: string, spec: ActorSpec) {
  const rows = readJson(path.join(root, 'registration.json'))
  if (!Array.isArray(rows) || rows.length !== spec.cells.length) throw new Error('精修注册记录不完整')
  const ids = new Set(spec.cells.map((cell) => cell.id))
  const frames = new Map<string, ReturnType<typeof edition>>()
  for (const row of rows) {
    if (!isPlainObject(row) || typeof row.cell !== 'string' || !ids.delete(row.cell))
      throw new Error('精修注册格重复或无效')
    const transform = validateRect(row.transform, spec.canvas, '精修注册')
    const art = edition(root, row.cell)
    const image = decodePng(fs.readFileSync(art.png))
    if (!equal(transform, project(spec, image).transform))
      throw new Error('精修注册与画布投影不符 ' + row.cell)
    frames.set(row.cell, art)
  }
  return frames
}
