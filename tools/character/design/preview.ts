import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import type { FrameSpec } from '../contracts/spec.ts'
import { project, composite } from '../image/alpha.ts'
import { decodePng, encodePng } from '../image/png.ts'
import { sameFile, createJsonOnce } from '../shared/files.ts'
import type { Camera, renderViews } from './adv.ts'

export function fileCopy(file: string, dest: string) {
  fs.mkdirSync(path.dirname(dest), { recursive: true })
  fs.copyFileSync(file, dest, fs.constants.COPYFILE_EXCL)
  if (!sameFile(file, dest)) throw new Error('复制期间图像发生变化')
  return dest
}

type Preview = {
  png: string
  camera: Camera
  frame: FrameSpec
  background: string
  lines: [string, string]
  views: typeof renderViews
}

// Rendering is independent of the final version number. Keep only encoded
// snapshots across the asynchronous render, then write the complete set at once.
export async function preparePreview(input: Preview, signal?: AbortSignal) {
  signal?.throwIfAborted()
  const { png, camera, frame, background, lines, views } = input
  const original = fs.readFileSync(png)
  const drawing = decodePng(original)
  const { image, transform, shifted } = project(frame, drawing)
  const registered = shifted ? encodePng(image.width, image.height, image.rgba) : original
  const stage = fs.mkdtempSync(path.join(os.tmpdir(), 'nekos-preview-'))
  try {
    const source = path.join(stage, 'input.png')
    fs.writeFileSync(source, registered, { flag: 'wx' })
    const shots = await views({ png: source, background, out: stage, camera, lines, signal })
    signal?.throwIfAborted()
    if (shots.game.length !== 4 || shots.blind.length !== 2 || new Set([...shots.game, ...shots.blind]).size !== 6)
      throw new Error('缺少实机预览画面')
    const snapshot = (file: string) => {
      if (!fs.lstatSync(file).isFile()) throw Error('预览图像必须是普通文件')
      return fs.readFileSync(file)
    }
    if (!original.equals(snapshot(png)) || !registered.equals(snapshot(source)))
      throw new Error('预览期间原图或配准图发生变化')
    const blind = shots.blind.map(snapshot), game = shots.game.map(snapshot)
    return (out: string, id: string) => {
      const save = (folder: string, bytes: Buffer, name = id) => {
        const file = path.join(out, folder, name + '.png')
        fs.mkdirSync(path.dirname(file), { recursive: true })
        fs.writeFileSync(file, bytes, { flag: 'wx' })
        if (!bytes.equals(snapshot(file))) throw Error('保存的预览与渲染结果不一致')
        return file
      }
      const sourceFile = save('originals', original)
      if (shifted) save('registered', registered)
      const base = decodePng(original)
      for (const color of ['black', 'white'] as const) {
        const pic = composite(base, color)
        save(color, encodePng(pic.width, pic.height, pic.rgba))
      }
      blind.forEach((bytes, i) => save(path.join('blind', id), bytes, String(i)))
      const files = game.map((bytes, i) => save(path.join('views', id), bytes, String(i)))
      createJsonOnce(path.join(out, 'registration.json'), [{ cell: id, transform, metrics: shots.metrics }])
      return { transform, metrics: shots.metrics, game: files, sourceFile }
    }
  } finally {
    fs.rmSync(stage, { recursive: true, force: true, maxRetries: 3 })
  }
}
