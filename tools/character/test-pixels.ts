import assert from 'node:assert/strict'
import test from 'node:test'
import { checkPixels, connectedComponents, frameDelta, pixelsEqual } from './image/pixels.ts'

test('四连通区域逐个访问，孤点和仅对角相邻的像素保持分离', () => {
  const mask = new Uint8Array(10 * 10)
  for (let y = 1; y <= 5; y++) for (let x = 1; x <= 5; x++) mask[y * 10 + x] = 1
  mask[6 * 10 + 6] = 1
  mask[8 * 10 + 8] = 1
  const sizes: number[] = []
  connectedComponents(mask, 10, 10, (points) => sizes.push(points.length))
  assert.deepEqual(sizes, [25, 1, 1])
})

test('选稿忽略全透明像素的隐藏颜色，返修授权和图差统计仍逐通道检查', () => {
  const a = { width: 4, height: 3, rgba: new Uint8Array(4 * 3 * 4) }
  const b = structuredClone(a)
  const allowed = new Uint8Array(4 * 3)
  assert.equal(frameDelta(a, b).bounds, null)
  assert.equal(checkPixels('edit', a, b, allowed), 0)

  b.rgba.set([21, 54, 89, 0], 4 * 6)
  assert(pixelsEqual(a, b))
  assert.throws(() => checkPixels('edit', a, b, allowed), /授权范围外.*pixel=6/)
  allowed[6] = 255
  assert.equal(checkPixels('edit', a, b, allowed), 1)
  b.rgba[4 * 9 + 3] = 1
  assert(!pixelsEqual(a, b))
  a.rgba[4 * 9 + 3] = 1
  b.rgba[4 * 9] = 1
  assert(!pixelsEqual(a, b))
  assert.deepEqual(frameDelta(a, b), {
    width: 4,
    height: 3,
    changed: 2,
    bounds: { left: 1, top: 1, right: 2, bottom: 2 },
  })
})

test('相同字节长度不能掩盖画幅变化，授权遮罩必须覆盖整张图', () => {
  const a = { width: 4, height: 3, rgba: new Uint8Array(4 * 3 * 4) }
  const b = { ...a, width: 3, height: 4 }
  assert(!pixelsEqual(a, b))
  assert.throws(() => frameDelta(a, b), /尺寸/)
  assert.throws(() => checkPixels('edit', a, b, new Uint8Array(12)), /尺寸/)
  assert.throws(() => checkPixels('edit', a, a, new Uint8Array(11)), /尺寸/)
})
