import fs from 'node:fs'
import path from 'node:path'
import os from 'node:os'
import test, { type TestContext } from 'node:test'
import assert from 'node:assert/strict'
import { frameView, renderViews, type ViewInput } from './design/adv.ts'
import { makeRectPng } from './test-fixtures/png.ts'
import { decodePng, encodePng } from './image/png.ts'

function fixture(t: TestContext): ViewInput {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'nekos-adv-views-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const png = path.join(root, 'test.png'),
    background = path.join(root, 'room.png')
  fs.writeFileSync(png, makeRectPng(160, 320, [45, 16, 115, 290], [221, 43, 73, 255]).buf)
  fs.writeFileSync(background, makeRectPng(64, 32, [0, 0, 64, 32], [37, 89, 114, 255]).buf)
  return {
    png,
    background,
    out: root,
    camera: 'thigh',
    lines: ['还热着。', '小心烫。'.repeat(25)],
    regions: [{ left: 50, top: 90, width: 62, height: 52 }],
  }
}
test('同画布按镜头取景，姿势改变头顶位置时不把较矮的角色拉高', () => {
  const source = { width: 920, height: 1840 },
    screen = { width: 1440, height: 900 }
  const frame = (camera: 'thigh' | 'waist', top: number, bottom: number) =>
    frameView(camera, screen, source, top, bottom, [780, 718])
  const mid = frame('thigh', 93, 730),
    near = frame('waist', 93, 730)
  assert(mid.height < near.height)
  assert.deepEqual(frame('thigh', 172, 730), mid)
  const lower = frame('waist', 93, 1180)
  assert(lower.clamped && lower.height < mid.height)
  assert(lower.top + (1180 * lower.height) / source.height <= 707)
  assert.throws(() => frameView('thigh', screen, source, 93, 640, [780, 35]), /取景空间/)
})
test('全身镜头沿用 ADV 贴底定位，如实报告对白遮挡的保护区', async (t) => {
  const input = fixture(t)
  const { metrics } = await renderViews({
    ...input,
    camera: 'full',
    regions: [{ left: 72, top: 270, width: 20, height: 20 }],
  })
  assert(Array.isArray(metrics) && metrics.length === 4)
  for (const row of metrics) {
    assert(Math.abs(row.height - row.actorHeight - row.actorTop) < 0.1)
    assert(row.regions[0].clearance < 0 && row.regions[0].occludedHeight > 0)
  }
})
test('ADV 预览拒绝空白素材、无效保护区和取消任务，不能覆盖已有截图', async (t) => {
  const args = fixture(t)
  await assert.rejects(
    renderViews({ ...args, regions: [{ left: 0, top: 33, width: 161, height: 30 }] }),
    /超出画布/,
  )
  await assert.rejects(renderViews({ ...args, lines: ['', '测试'] }), /对白/)
  await assert.rejects(renderViews({ ...args, signal: AbortSignal.abort() }), { name: 'AbortError' })
  const old = path.join(args.out, 'desktop-blind.png')
  fs.writeFileSync(old, 'protected')
  await assert.rejects(renderViews(args), /已有 ADV/)
  assert.equal(fs.readFileSync(old, 'utf8'), 'protected')
  fs.writeFileSync(args.png, makeRectPng(160, 320, [0, 0, 0, 0]).buf)
  await assert.rejects(renderViews(args), /区域为空/)
  fs.writeFileSync(args.png, makeRectPng(160, 320, [25, 10, 95, 290], [99, 43, 73, 255], [0, 255, 0, 255]).buf)
  await assert.rejects(renderViews(args), /透明背景.*触边/)
})
test('在真实 ADV 中核验两种视口、无文字盲图、短长对白和相同人物注册', async (t) => {
  const input = fixture(t)
  const { width, height, rgba } = decodePng(fs.readFileSync(input.png))
  rgba.set([33, 44, 55, 3], 0)
  const original = encodePng(width, height, rgba)
  fs.writeFileSync(input.png, original)
  const { blind, game, metrics } = await renderViews(input)
  assert.deepEqual(fs.readFileSync(input.png), original)
  assert.equal(blind.length, 2)
  assert.equal(game.length, 4)
  assert(Array.isArray(metrics))
  assert.equal(metrics.length, 4)
  for (const [i, [width, height]] of [
    [1440, 900],
    [844, 390],
  ].entries()) {
    const [a, b] = metrics.slice(2 * i, 2 * i + 2)
    assert.equal(a.actorHeight, b.actorHeight)
    assert.equal(a.actorTop, b.actorTop)
    assert.equal(a.actorLeft, b.actorLeft)
    assert.equal(a.actorWidth, b.actorWidth)
    assert.equal(a.sourceCutoffY, b.sourceCutoffY)
    assert(a.sourceCutoffY > 142)
    assert.equal(a.boxTop, b.boxTop)
    assert(a.figure.screenTop >= 0 && b.figure.occludedHeight > 0)
    assert(b.regions[0].clearance > 0 && b.regions[0].occludedHeight === 0)
    const shots = [blind[i], game[2 * i], game[2 * i + 1]].map((f) => {
      assert(path.isAbsolute(f))
      const png = decodePng(fs.readFileSync(f))
      assert.equal(png.width, width)
      assert.equal(png.height, height)
      return png.rgba
    })
    const pixel = (shot: Uint8Array, x: number, y: number) => [
      ...shot.slice((y * width + x) * 4, (y * width + x) * 4 + 3),
    ]
    for (const shot of shots) {
      assert.deepEqual(pixel(shot, width / 2, Math.floor(height / 3)), [221, 43, 73])
      assert.deepEqual(pixel(shot, 10, Math.floor(height / 3)), [37, 89, 114])
    }
    // A translucent shadow spans the stage. The original image still
    // contributes to the corner, with identical shading at either length.
    const x = Math.round(width * 0.14)
    const y = Math.round(height * 0.93)
    assert.deepEqual(pixel(shots[0], x, y), [37, 89, 114])
    for (const shot of shots.slice(1)) {
      assert.notDeepEqual(pixel(shot, x, y), [37, 89, 114])
    }
    assert.deepEqual(pixel(shots[0], 10, height - 10), [37, 89, 114])
    const corner = pixel(shots[1], 10, height - 10)
    assert.deepEqual(corner, pixel(shots[2], 10, height - 10))
    assert(corner[2] < 114 && corner[2] > corner[0])
    assert.notDeepEqual(shots[1], shots[2])
  }
})
