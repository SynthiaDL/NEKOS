import assert from 'node:assert/strict'
import test from 'node:test'
import { validateRect } from './contracts/manifest-boundary.ts'
import { frameSpec } from './contracts/spec.ts'
import { artworkBounds, composite, project } from './image/alpha.ts'
import { decodePng } from './image/png.ts'
import { makeRectPng } from './test-fixtures/png.ts'

function frame(width = 80, height = 120, margin = 3) {
  return frameSpec({ canvas: { width, height }, margin })
}

function drawing(rect: [number, number, number, number], width = 80, height = 120) {
  return { width, height, rgba: makeRectPng(width, height, rect).rgba }
}

test('原图及仅平移的投影逐通道保留原生透明度和隐藏颜色', () => {
  const source = drawing([10, 8, 50, 110])
  const start = (40 * source.width + 15) * 4
  const samples = [7, 9, 12, 1, 16, 23, 78, 128, 43, 54, 98, 255, 32, 67, 45, 0]
  source.rgba.set(samples, start)
  for (const left of [0, 3]) {
    const width = source.width + left * 2
    const spec = frame(width, source.height)
    const input = { ...source, rgba: source.rgba.slice() }
    const { image, transform } = project(spec, input)
    assert.deepEqual(transform, { left, top: 0, width: source.width, height: source.height })
    const at = (40 * width + 15 + left) * 4
    assert.deepEqual([...image.rgba.slice(at, at + 16)], samples)
    assert.deepEqual([...input.rgba.slice(start, start + 16)], samples)
  }
})

test('黑底使用原尺寸前景的直通透明度，保留部分覆盖与高光，不改透明像素的隐藏色', () => {
  const rgba = Uint8Array.of(255, 129, 13, 0, 255, 129, 13, 128, 255, 255, 255, 255)
  const copy = rgba.slice()
  const black = composite({ width: 3, height: 1, rgba }, 'black')
  assert.deepEqual(black, {
    width: 3, height: 1, rgba: Uint8Array.of(0, 0, 0, 255, 128, 65, 7, 255, 255, 255, 255, 255),
  })
  assert.deepEqual(rgba, copy)
})

test('微弱边框不改变主体范围，半透明发丝、背景与内部空隙逐通道保留', () => {
  const spec = frame()
  const src = drawing([12, 8, 72, 110])
  for (let i = 0; i < src.rgba.length; i += 4) {
    if (src.rgba[i + 3]) src.rgba[i + 3] = 252
    else src.rgba.set([21, 144, 58, (i / 4) % 4], i)
  }
  src.rgba.set([88, 31, 99, 4], (8 * 80 + 11) * 4)
  src.rgba.set([47, 173, 99, 0], (44 * 80 + 55) * 4)
  const before = src.rgba.slice()
  assert.deepEqual(artworkBounds(src), { left: 11, top: 8, width: 61, height: 102 })
  const projection = project(spec, src)
  assert.equal(projection.shifted, false)
  assert.deepEqual(projection.image.rgba, before)
  const moved = project({ ...spec, canvas: { width: 86, height: 120 } }, src)
  assert.equal(moved.transform.left, 3)
  for (let y = 0; y < src.height; y++) {
    const offset = (y * 86 + 3) * 4
    assert.deepEqual(moved.image.rgba.subarray(offset, offset + 320), before.subarray(y * 320, y * 320 + 320))
  }
  assert.deepEqual(src.rgba, before)
})

test('空白、只有底噪、不透明背景和四边任一点可见均拒收', () => {
  const spec = frame()
  for (const alpha of [0, 1, 3, 4, 255]) {
    const src = drawing([0, 0, 80, 120])
    for (let i = 3; i < src.rgba.length; i += 4) src.rgba[i] = alpha
    assert.throws(() => project(spec, src), alpha <= 3 ? /区域为空/ : /透明背景.*触边/)
  }
  for (const pixel of [37, 80 * 119 + 21, 80 * 44, 80 * 55 + 79]) {
    const src = drawing([11, 16, 64, 100])
    src.rgba[pixel * 4 + 3] = 4
    assert.throws(() => project(spec, src), /触边/)
  }
})

test('白底合成仅使用源 Alpha，透明像素不泄露颜色', () => {
  const rgba = Uint8Array.of(13, 57, 88, 0, 255, 129, 13, 128, 14, 124, 209, 255)
  assert.deepEqual(composite({ width: 3, height: 1, rgba }, 'white').rgba,
    Uint8Array.of(255, 255, 255, 255, 255, 192, 134, 255, 14, 124, 209, 255))
})

test('偏向任一边的原画保留完整注册矩形、等比缩放和四边留白', () => {
  const spec = frame()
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
    const b = artworkBounds(image)
    assert(b.left >= spec.margin && b.top >= spec.margin)
    assert(b.left + b.width <= width - spec.margin && b.top + b.height <= height - spec.margin)
  }
})

test('保留已经合规的原生注册和取整后刚好容纳整张原画的注册', () => {
  const spec = frame()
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
  const square = (size: number, margin: number) => frame(size, size, margin)
  assert.throws(() => project(frame(), drawing([0, 8, 72, 110])), /触边/)
  const subject = drawing([12, 8, 72, 110])
  for (const size of [7, 10]) assert.throws(() => project(square(size, 3), subject), /无法容纳/)
  assert.throws(() => project(square(11, 3), drawing([2, 1, 98, 2], 100, 3)), /无法容纳/)
  assert.throws(() => project(square(11, 3), drawing([44, 40, 45, 41])), /区域为空/)
  assert.throws(() => project(square(80, 8), drawing([1, 1, 9, 9], 10, 10)), /侵入安全留白/)
})

test('外伸的手臂不会带动整张立绘居中', () => {
  const definition = frame()
  const base = decodePng(makeRectPng(80, 120, [26, 10, 54, 110], [100, 100, 170, 255]).buf)
  const shifted = base.rgba.slice()
  for (let y = 40; y < 70; y++) for (let x = 8; x < 17; x++) shifted.set([236, 175, 140, 255], (y * 80 + x) * 4)
  for (let y = 70; y < 85; y++) for (let x = 8; x < 26; x++) shifted.set([100, 100, 170, 255], (y * 80 + x) * 4)
  const img = { ...base, rgba: shifted }
  assert.equal(project(definition, img).transform.left, project(definition, base).transform.left)
})
