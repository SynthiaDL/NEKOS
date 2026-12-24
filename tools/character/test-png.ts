import assert from 'node:assert/strict'
import fs from 'node:fs'
import { test } from 'node:test'
import { crc32, deflateSync } from 'node:zlib'
import { decodePng, encodePng, restoreClearedRgb } from './image/png.ts'

// Independent wire fixtures also exercise formats the production encoder never emits.
const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])

function chunk(type: string, bytes: readonly number[] | Buffer) {
  const result = Buffer.alloc(bytes.length + 12)
  result.writeUInt32BE(bytes.length)
  result.write(type, 4)
  result.set(bytes, 8)
  result.writeUInt32BE(crc32(result.subarray(4, -4)), result.length - 4)
  return result
}

function header(width: number, height: number, depth: number, colorType: number, interlace = 0) {
  const bytes = Buffer.alloc(13)
  bytes.writeUInt32BE(width)
  bytes.writeUInt32BE(height, 4)
  bytes.set([depth, colorType, 0, 0, interlace], 8)
  return chunk('IHDR', bytes)
}

function png(ihdr: Buffer, rows: number[], ...extra: Buffer[]) {
  const data = deflateSync(Buffer.from(rows), { level: 6 })
  return Buffer.concat([signature, ihdr, ...extra, chunk('IDAT', data), chunk('IEND', [])])
}

test('透明色恢复只补同尺寸的清零像素，保留色彩信息、非零 RGB 和透明度',()=>{
  const base=decodePng(png(header(5,1,8,6),[0, 56,9,47,0, 56,9,47,0, 56,9,47,1, 56,9,47,0, 56,9,47,255]))
  const srgb=chunk('sRGB',[0]),gamma=chunk('gAMA',[0,0,177,143])
  const pixels=[0,0,0,0, 0,0,3,0, 0,0,0,0, 0,0,0,1, 33,17,0,245]
  const source=png(header(5,1,8,6),[0,...pixels],srgb,gamma)
  const fixed=restoreClearedRgb(base,source)
  assert(fixed.includes(srgb)&&fixed.includes(gamma))
  assert.deepEqual([...decodePng(fixed).rgba],[56,9,47,0,...pixels.slice(4)])
  assert.deepEqual([...decodePng(source).rgba],pixels)
  assert.equal(restoreClearedRgb(base,fixed),fixed)
  const resized=png(header(1,5,8,6),[...Array(25).fill(0)])
  assert.equal(restoreClearedRgb(base,resized),resized)
  const lowAlpha=png(header(5,1,16,6),[0,...Array(5).fill([44,0,7,0,29,0,0,1]).flat()])
  assert.equal(restoreClearedRgb(base,lowAlpha),lowAlpha)
  assert.equal(restoreClearedRgb(decodePng(lowAlpha),source),source)
})

test('五种 PNG 滤波均解回相同像素，编码逐字节符合固定的 RGBA8 输出', () => {
  const a = [10, 20, 30, 40]
  const b = [2, 4, 6, 8]
  const c = [100, 80, 60, 40]
  const d = [11, 22, 33, 44]
  const rgba = Uint8Array.of(...a, ...b, ...c, ...d)
  const ihdr = header(2, 2, 8, 6)
  const plain = png(ihdr, [0, ...a, ...b, 0, ...c, ...d])
  const padded = Uint8Array.of(7, ...rgba, 9)
  assert.deepEqual(encodePng(2, 2, padded.subarray(1, -1)), plain)
  assert.deepEqual(encodePng(2, 2, rgba), plain)
  assert.throws(() => encodePng(2, 2, padded), /长度不匹配/)
  assert.throws(() => encodePng(0, 2, rgba), /编码尺寸/)
  for (const encoded of [
    plain,
    png(ihdr, [1, ...a, 248, 240, 232, 224, 1, ...c, 167, 198, 229, 4]),
    png(ihdr, [2, ...a, ...b, 2, 90, 60, 30, 0, 9, 18, 27, 36]),
    png(ihdr, [3, ...a, 253, 250, 247, 244, 3, 95, 70, 45, 20, 216, 236, 0, 20]),
    png(ihdr, [4, ...a, 248, 240, 232, 224, 4, 90, 60, 30, 0, 167, 198, 3, 36]),
  ]) {
    const decoded = decodePng(encoded)
    assert.deepEqual(decoded, { width: 2, height: 2, bitDepth: 8, colorType: 6, rgba })
    decoded.rgba.slice().fill(0)
    assert.deepEqual(decoded.rgba, rgba, '派生画布必须使用独立像素副本')
  }
})

test('完全透明像素保留颜色，灰度与 RGB 透明键只命中完整的原始样本', () => {
  const hidden = [12, 34, 56, 0]
  assert.deepEqual([...decodePng(png(header(1, 1, 8, 6), [0, ...hidden])).rgba], hidden)
  const rgb = png(header(2, 1, 8, 2), [0, 12, 34, 56, 12, 34, 57], chunk('tRNS', [0, 12, 0, 34, 0, 56]))
  assert.deepEqual([...decodePng(rgb).rgba], [...hidden, 12, 34, 57, 255])
  for (const [depth, packed, key, value] of [[1, 128, 1, 255], [2, 128, 2, 170], [4, 64, 4, 68], [8, 123, 123, 123]]) {
    const samples = depth === 8 ? [packed, 0] : [packed]
    const gray = png(header(2, 1, depth, 0), [0, ...samples], chunk('tRNS', [0, key]))
    assert.deepEqual([...decodePng(gray).rgba], [value, value, value, 0, 0, 0, 0, 255])
  }
  const grayAlpha = png(header(2, 1, 8, 4), [0, 72, 0, 28, 113])
  assert.deepEqual([...decodePng(grayAlpha).rgba], [72, 72, 72, 0, 28, 28, 28, 113])
})

test('原稿保留 16 位元数据并取高字节，透明键在截位之前判断', () => {
  const source = png(header(1, 1, 16, 6), [0, 0, 255, 1, 255, 2, 255, 255, 255])
  const decoded = decodePng(source)
  assert.equal(decoded.bitDepth, 16)
  assert.equal(decoded.colorType, 6)
  assert.deepEqual([...decoded.rgba], [0, 1, 2, 255])
  const key = [31, 255, 66, 255, 90, 1]
  const rgb = png(header(2, 1, 16, 2), [0, ...key, 31, 255, 66, 255, 90, 2], chunk('tRNS', key))
  assert.deepEqual([...decodePng(rgb).rgba], [31, 66, 90, 0, 31, 66, 90, 255])
  const gray = png(header(2, 1, 16, 0), [0, 5, 255, 5, 254], chunk('tRNS', [5, 255]))
  assert.deepEqual([...decodePng(gray).rgba], [5, 5, 5, 0, 5, 5, 5, 255])
  const grayAlpha = png(header(1, 1, 16, 4), [0, 44, 255, 128, 0])
  assert.deepEqual([...decodePng(grayAlpha).rgba], [44, 44, 44, 128])
})

test('索引色透明度按调色板顺序展开，保留行尾填充和缺省不透明项', () => {
  const palette = chunk('PLTE', [47, 61, 122, 1, 2, 3, 4, 5, 6])
  const indexed = png(header(3, 2, 2, 3), [0, 0b00011011, 0, 0b10010011], palette, chunk('tRNS', [0, 127]))
  const a = [47, 61, 122, 0], b = [1, 2, 3, 127], c = [4, 5, 6, 255]
  assert.deepEqual([...decodePng(indexed).rgba], [...a, ...b, ...c, ...c, ...b, ...a])
  assert.throws(() => decodePng(png(header(1, 1, 1, 3), [0, 0])), /PLTE/)
  assert.throws(() => decodePng(png(header(1, 1, 2, 3), [0, 0xc0], palette)), /调色板索引越界/)
})

test('按声明尺寸读取像素，允许多余的解压字节，拒绝不完整的扫描行', () => {
  const ihdr = header(1, 1, 8, 6)
  const row = [0, 12, 34, 56, 0]
  const expected = decodePng(png(ihdr, row))
  assert.deepEqual(decodePng(png(ihdr, [...row, 7])), expected)
  assert.deepEqual(decodePng(png(ihdr, [...row, ...new Array(1024).fill(1)])), expected)
  assert.throws(() => decodePng(png(ihdr, row.slice(0, -1))), /Not enough image data/)
})

test('多个 IDAT 可以共同组成画面，所有块均需通过 CRC，IEND 后不得夹带数据', () => {
  const ihdr = header(1, 1, 8, 6)
  const row = [0, 1, 2, 3, 4]
  const auxiliary = chunk('vpAg', [7])
  const compressed = deflateSync(Buffer.from(row))
  const split = Buffer.concat([
    signature, ihdr, auxiliary,
    chunk('IDAT', compressed.subarray(0, 2)), chunk('IDAT', compressed.subarray(2)), chunk('IEND', []),
  ])
  assert.deepEqual([...decodePng(new Uint8Array(split)).rgba], row.slice(1))
  for (const offset of [32, 33 + auxiliary.length - 1, split.length - 13, split.length - 1]) {
    const bad = Buffer.from(split)
    bad[offset] ^= 0xff
    assert.throws(() => decodePng(bad), /CRC/)
  }
  assert.throws(() => decodePng(Buffer.concat([signature, ihdr, chunk('IEND', [])])), /缺少 IDAT/)
  assert.throws(() => decodePng(split.subarray(0, -12)), /缺少 IEND/)
  assert.throws(() => decodePng(Buffer.concat([split, Buffer.from([0])])), /文件尾无效/)
})

test('拒收截断、重复头、超大尺寸、交错和无效色深', () => {
  const ihdr = header(1, 1, 8, 6)
  assert.throws(() => decodePng(Buffer.from('bad')), /文件头/)
  assert.throws(() => decodePng(signature), /IHDR/)
  assert.throws(() => decodePng(png(ihdr, [], ihdr)), /IHDR.*重复/)
  assert.throws(() => decodePng(png(header(16385, 1, 8, 6), [])), /尺寸超出/)
  assert.throws(() => decodePng(png(header(1, 1, 8, 6, 1), [])), /交错/)
  assert.throws(() => decodePng(png(header(1, 1, 4, 2), [])), /Unsupported bit depth/)
  assert.throws(() => decodePng(png(header(1, 1, 16, 3), [])), /Unsupported bit depth/)
  assert.throws(() => decodePng(png(header(1, 1, 8, 2), [], chunk('tRNS', [0, 1]))), /tRNS/)
})

test('随仓库提供的实机背景可解码', () => {
  const real = decodePng(fs.readFileSync(new URL('../../content/nekopara/assets/backgrounds/living-morning.png', import.meta.url)))
  assert(real.width > 100 && real.height > 100)
  assert.equal(real.rgba.length, real.width * real.height * 4)
})
