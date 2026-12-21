import assert from 'node:assert/strict'
import test from 'node:test'
import { validateRect } from './contracts/manifest-boundary.ts'
import { actorSpec } from './contracts/spec.ts'
import { bounds, foreground, project } from './image/matte.ts'
import { decodePng } from './image/png.ts'
import { matrixFixture } from './test-fixtures/matrix.ts'
import { makeRectPng } from './test-fixtures/png.ts'

function drawing(rect: [number, number, number, number], width = 80, height = 120) {
  return { width, height, rgba: makeRectPng(width, height, rect).rgba }
}

test('透明画布上的可见像素原样贴入，隐藏颜色仅留在原稿，贴入支持偏移', () => {
  const source = drawing([10, 8, 50, 110])
  const start = (40 * source.width + 15) * 4
  const samples = [7, 9, 12, 1, 16, 23, 78, 128, 43, 54, 98, 255, 32, 67, 45, 0]
  source.rgba.set(samples, start)
  for (const left of [0, 3]) {
    const width = source.width + left * 2
    const spec = actorSpec({ ...matrixFixture(), canvas: { width, height: source.height } })
    const input = { ...source, rgba: source.rgba.slice() }
    const { image, transform } = project(spec, input)
    assert.deepEqual(transform, { left, top: 0, width: source.width, height: source.height })
    const at = (40 * width + 15 + left) * 4
    assert.deepEqual([...image.rgba.slice(at, at + 16)], [...samples.slice(0, 12), 0, 0, 0, 0])
    assert.deepEqual([...input.rgba.slice(start, start + 16)], samples)
  }
})

test('抑制深色轮廓外侧的反向过冲，保留原稿、白色高光、浅色布料、细线和已有透明度', () => {
  const bg = [243, 242, 237, 255]
  const { rgba } = makeRectPng(40, 40, [8, 8, 32, 32], [83, 82, 77, 255], bg)
  const offset = (x: number, y: number) => (40 * y + x) * 4
  const bright = [250, 249, 244, 255]
  const white = [255, 255, 255, 255]
  const cloth = [250, 229, 216, 255]
  const ink = [128, 116, 99, 255]
  for (let x = 12; x < 21; x++) {
    rgba.set(bright, offset(x, 7))
    rgba.set(white, offset(x, 32))
    rgba.set(bright, offset(x, 22))
    rgba.set(cloth, offset(x, 23))
  }
  for (let y = 2; y < 8; y++) rgba.set(ink, offset(26, y))
  const src = { width: 40, height: 40, rgba }
  const copy = rgba.slice()
  const fg = foreground(src)
  assert.deepEqual(src.rgba, copy)
  assert.equal(fg[offset(16, 7) + 3], 0)
  for (const [x, y] of [[16, 32], [16, 22], [16, 23], [26, 2], [16, 8]]) {
    const i = offset(x, y)
    assert.deepEqual(fg.slice(i, i + 4), copy.slice(i, i + 4))
  }
  for (const i of [0, 39, 1560, 1599]) rgba[i * 4 + 3] = 0
  assert.deepEqual(foreground(src), rgba)
})

test('偏向任一边的原画保留完整注册矩形、等比缩放和四边留白', () => {
  const spec = actorSpec(matrixFixture())
  const { width, height } = spec.canvas
  const cases = [
    { source: drawing([1, 10, 60, 110]), expected: { left: 4, top: 3, width: 76, height: 114 } },
    { source: drawing([20, 10, 79, 110]), expected: { left: 0, top: 3, width: 76, height: 114 } },
    { source: drawing([20, 1, 60, 100]), expected: { left: 2, top: 4, width: 77, height: 116 } },
    { source: drawing([20, 20, 60, 119]), expected: { left: 2, top: 0, width: 77, height: 116 } },
    { source: drawing([1, 2, 60, 100]), expected: { left: 4, top: 3, width: 76, height: 114 } },
  ]
  for (const { source, expected } of cases) {
    const { image, transform } = project(spec, source)
    assert.deepEqual(validateRect(transform, spec.canvas, '注册'), expected)
    const mask = Uint8Array.from({ length: width * height }, (_, i) => image.rgba[i * 4 + 3])
    const b = bounds(mask, width)
    assert(b.left >= spec.margin && b.top >= spec.margin)
    assert(b.left + b.width <= width - spec.margin && b.top + b.height <= height - spec.margin)
  }
})

test('保留已经合规的原生注册和取整后刚好容纳整张原画的注册', () => {
  const spec = actorSpec(matrixFixture())
  const original = drawing([12, 8, 72, 110])
  const same = project(spec, original)
  assert.deepEqual(same.transform, { left: 0, top: 0, width: 80, height: 120 })
  assert.deepEqual(same.image.rgba, original.rgba)
  // The source fits at a width of 78 after rounding. Capping the common
  // scale at 78/64 unconditionally would also shorten the height to 119.
  const fits = project(spec, drawing([2, 12, 48, 85], 64, 98))
  assert.deepEqual(fits.transform, { left: 2, top: 0, width: 78, height: 120 })
})

test('投影拒绝触边、留白后尺寸不足、缩放后前景消失或侵入安全留白', () => {
  const matrix = matrixFixture()
  const square = (size: number, margin: number) =>
    actorSpec({ ...matrix, canvas: { width: size, height: size }, margin })
  assert.throws(() => project(actorSpec(matrix), drawing([0, 8, 72, 110])), /触边/)
  const subject = drawing([12, 8, 72, 110])
  for (const size of [7, 10]) assert.throws(() => project(square(size, 3), subject), /无法容纳/)
  assert.throws(() => project(square(11, 3), drawing([2, 1, 98, 2], 100, 3)), /无法容纳/)
  assert.throws(() => project(square(11, 3), drawing([44, 40, 45, 41])), /区域为空/)
  assert.throws(() => project(square(80, 8), drawing([1, 1, 9, 9], 10, 10)), /侵入安全留白/)
})

test('米白围裙下摆色差很小时仍连续，同时识别被手臂围住的背景', () => {
  const src = decodePng(makeRectPng(80, 120, [10, 10, 65, 100], [30, 40, 50, 255], [243, 242, 237, 255]).buf)
  for (let y = 30; y < 38; y++)
    for (let x = 20; x < 51; x++) {
      src.rgba.set([246, 238, 236, 255], 4 * (y * 80 + x))
      src.rgba.set([243, 242, 237, 255], 4 * ((y + 25) * 80 + x))
    }
  const filled = foreground(src)
  assert.equal(filled[4 * (34 * 80 + 40) + 3], 255)
  assert.equal(filled[4 * (59 * 80 + 40) + 3], 0)
})

test('外伸的手臂不会带动整张立绘居中', () => {
  const definition = actorSpec(matrixFixture())
  const base = decodePng(makeRectPng(80, 120, [26, 10, 54, 110], [100, 100, 170, 255]).buf)
  const shifted = base.rgba.slice()
  for (let y = 40; y < 70; y++) for (let x = 8; x < 17; x++) shifted.set([236, 175, 140, 255], (y * 80 + x) * 4)
  for (let y = 70; y < 85; y++) for (let x = 8; x < 26; x++) shifted.set([100, 100, 170, 255], (y * 80 + x) * 4)
  const img = { ...base, rgba: shifted }
  assert.equal(project(definition, img).transform.left, project(definition, base).transform.left)
})
