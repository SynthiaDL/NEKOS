import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { limitsFor } from './board/paint.ts'
import { encodePng } from './image/png.ts'
import { makeRectPng } from './test-fixtures/png.ts'

test('局部修改只允许矩形并集，空隙里的隐藏色、透明度和画幅变化均拒收', t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'board-scope-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  const source = path.join(dir, 'source.png')
  const result = path.join(dir, 'result.png')
  const { buf, rgba } = makeRectPng(12, 12, [2, 2, 10, 8])
  fs.writeFileSync(source, buf)
  const local = limitsFor(source, { kind: 'local', regions: [
    { left: 2, top: 2, width: 3, height: 8 },
    { left: 4, top: 2, width: 2, height: 8 },
    { left: 7, top: 2, width: 2, height: 8 },
  ] })
  for (const x of [2, 4, 5, 7, 8]) rgba[4 * (12 * 4 + x)]++
  fs.writeFileSync(result, encodePng(12, 12, rgba))
  assert.equal(local(result), 5)
  for (const i of [4 * (12 * 4 + 6), 4 * (12 * 9 + 6), 4 * (12 * 9 + 6) + 3]) {
    const outside = rgba.slice()
    outside[i]++
    fs.writeFileSync(result, encodePng(12, 12, outside))
    assert.throws(() => local(result), /授权范围外/)
  }
  fs.writeFileSync(result, makeRectPng(13, 12, [2, 2, 10, 8]).buf)
  assert.throws(() => local(result), /尺寸不一致/)
  assert.deepEqual(fs.readFileSync(source), buf)
})
