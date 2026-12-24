import fs from 'node:fs'
import path from 'node:path'
import { isPlainObject, requireNonEmptyString as text, resolveSafeRelativePath } from '../contracts/manifest-boundary.ts'
import { frameSpec } from '../contracts/spec.ts'
import { readJson } from '../shared/files.ts'
import { decodePng } from '../image/png.ts'
import { artworkBounds } from '../image/alpha.ts'
import type { Camera } from './adv.ts'

function camera(value: unknown): Camera {
  if (value !== 'full' && value !== 'thigh' && value !== 'waist') throw new Error('未知镜头')
  return value
}

export function loadPreview(file: string) {
  return previewInput(readJson(file),path.dirname(file),path.dirname(file))
}

export function previewInput(doc: unknown, imageDir: string, backgroundDir: string) {
  const fields = ['image', 'frame', 'background', 'camera', 'lines']
  if (!isPlainObject(doc) || Object.keys(doc).length !== fields.length || fields.some(key => !Object.hasOwn(doc, key)))
    throw new Error('预览字段不匹配 ' + fields.join(','))
  const png = (dir:string,rel: unknown, field: string) =>
    resolveSafeRelativePath(dir, rel, field, { allowedExtensions: ['.png'] }).absolute
  const image = png(imageDir, doc.image, '透明原画')
  const background = png(backgroundDir, doc.background, '场景背景')
  artworkBounds(decodePng(fs.readFileSync(image)))
  decodePng(fs.readFileSync(background))
  if (!Array.isArray(doc.lines) || doc.lines.length !== 2) throw new Error('需要长短对白')
  const lines: [string, string] = [text(doc.lines[0], '短对白'), text(doc.lines[1], '长对白')]
  return { image, frame: frameSpec(doc.frame), background, camera: camera(doc.camera), lines }
}
