import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import test, { type TestContext } from 'node:test'
import { loadPreview } from './design/brief.ts'
import { previewForeground } from './preview-foreground.ts'
import type { ViewInput } from './design/adv.ts'
import { decodePng, encodePng } from './image/png.ts'
import { sameFile, writeJsonAtomic } from './shared/files.ts'
import { makeRectPng } from './test-fixtures/png.ts'

function fixture(t: TestContext) {
  const base = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-preview-'))
  t.after(() => fs.rmSync(base, { recursive: true, force: true }))
  const doc = {
    image: 'actor.png',
    background: 'room.png',
    frame: { canvas: { width: 80, height: 120 }, margin: 3 },
    camera: 'thigh',
    lines: ['short', 'a longer line'],
  }
  const input = path.join(base, doc.image)
  const spec = path.join(base, 'preview.json')
  fs.writeFileSync(input, makeRectPng(80, 120, [15, 10, 64, 110]).buf)
  fs.writeFileSync(path.join(base, doc.background), makeRectPng(120, 80, [0, 0, 120, 80]).buf)
  writeJsonAtomic(spec, doc)
  const views = async ({ png, out }: ViewInput) => {
    const files = Array.from({ length: 6 }, (_, i) => {
      const file = path.join(out, i + '.png')
      fs.copyFileSync(png, file)
      return file
    })
    return { blind: files.slice(0, 2), game: files.slice(2), metrics: {} }
  }
  return { base, spec, doc, input, out: path.join(base, 'preview'), views }
}

test('独立预览从同一份透明原图生成黑白底和实机证据，不改写输入或覆盖既有预览', async t => {
  const { base, spec, input, out, views } = fixture(t)
  const { width, height, rgba } = decodePng(fs.readFileSync(input))
  rgba.set([39, 100, 10, 3], 0)
  rgba.set([90, 100, 85, 0], 4)
  const at = 4 * (width * 50 + 15)
  rgba.set([255, 129, 13, 128], at)
  const bytes = encodePng(width, height, rgba)
  fs.writeFileSync(input, bytes)
  const local = await previewForeground(spec, out, views)
  assert.deepEqual(local.transform, { left: 0, top: 0, width, height })
  assert.deepEqual(fs.readFileSync(input), bytes)
  for (const name of ['originals/actor.png', 'views/actor/0.png', 'blind/actor/1.png'])
    assert(sameFile(input, path.join(out, name)))
  const check = (color: string) => decodePng(fs.readFileSync(path.join(out, color, 'actor.png'))).rgba.slice(at, at + 4)
  assert.deepEqual(check('black'), Uint8Array.of(128, 65, 7, 255))
  assert.deepEqual(check('white'), Uint8Array.of(255, 192, 134, 255))
  assert(!fs.existsSync(path.join(out, 'registered')))
  await assert.rejects(previewForeground(spec, out, views), /EEXIST/)
  const stop = path.join(base, 'stop')
  await assert.rejects(previewForeground(spec, stop, views, AbortSignal.abort()), { name: 'AbortError' })
  assert(!fs.existsSync(stop))
})

test('独立预览拒绝实色底立绘和旧画幅，场景可使用普通 PNG', async t => {
  const { spec, input, out, views, doc } = fixture(t)
  assert.equal(loadPreview(spec).image, input)
  const flat = makeRectPng(80, 120, [15, 10, 64, 110], [84, 35, 75, 255], [255, 255, 255, 255]).buf
  fs.writeFileSync(input, flat)
  await assert.rejects(previewForeground(spec, out, views), /透明背景/)
  assert.deepEqual(fs.readFileSync(input), flat)
  assert(!fs.existsSync(out))
  fs.writeFileSync(input, makeRectPng(80, 120, [10, 8, 64, 110]).buf)
  assert(!Object.hasOwn(doc.frame, 'background'))
  writeJsonAtomic(spec, { ...doc, frame: { ...doc.frame, background: [255, 255, 255] } })
  assert.throws(() => loadPreview(spec), /画幅字段/)
})

test('需要配准的原画完整留存，取景只使用派生的配准画布', async t => {
  const { input, out, spec, views } = fixture(t)
  const bytes = makeRectPng(80, 120, [2, 7, 52, 110]).buf
  fs.writeFileSync(input, bytes)
  const { transform } = await previewForeground(spec, out, views)
  assert(transform.left > 0)
  const registered = path.join(out, 'registered/actor.png')
  assert(!sameFile(registered, input))
  assert(sameFile(input, path.join(out, 'originals/actor.png')))
  assert(sameFile(registered, path.join(out, 'views/actor/2.png')))
})

test('镜头渲染期间篡改画面副本会拒收并保留原稿', async t => {
  const { input, spec, out, views } = fixture(t)
  const before = fs.readFileSync(input)
  let stage = ''
  await assert.rejects(previewForeground(spec, out, async args => {
    stage = args.out
    assert(sameFile(args.png, input))
    const result = await views(args)
    fs.appendFileSync(args.png, ' ')
    return result
  }), /预览期间原图或配准图发生变化/)
  assert(stage && !fs.existsSync(stage))
  assert.deepEqual(fs.readFileSync(input), before)
  assert(!fs.existsSync(path.join(out, 'registration.json')))
})

test('取景时配准副本被替换必须在保存截图前失败，保留原始画稿', async t => {
  const { input, spec, out, views } = fixture(t)
  const raw = makeRectPng(64, 96, [8, 7, 56, 87]).buf
  fs.writeFileSync(input, raw)
  await assert.rejects(previewForeground(spec, out, async args => {
    assert(!sameFile(args.png, input))
    const result = await views(args)
    fs.writeFileSync(args.png, raw)
    return result
  }), /预览期间原图或配准图发生变化/)
  assert.deepEqual(fs.readFileSync(input), raw)
  assert(!fs.existsSync(path.join(out, 'views')))
})

test('预览期间原始输入改变或截图不完整时不写配准记录', async t => {
  const { input, spec, out, views } = fixture(t)
  await assert.rejects(previewForeground(spec, out, async args => {
    const shots = await views(args)
    fs.writeFileSync(input, makeRectPng(80, 120, [12, 10, 63, 110]).buf)
    return shots
  }), /预览期间原图或配准图发生变化/)
  assert(!fs.existsSync(path.join(out, 'registration.json')))
  for (const mode of ['duplicate', 'missing'] as const) {
    const next = out + '-' + mode
    await assert.rejects(previewForeground(spec, next, async args => {
      const shots = await views(args)
      if (mode === 'duplicate') shots.game[0] = shots.blind[0]
      else shots.game.pop()
      return shots
    }), /缺少实机预览画面/)
    assert(!fs.existsSync(path.join(next, 'registration.json')))
  }
})
