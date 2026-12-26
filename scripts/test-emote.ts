import assert from 'node:assert/strict'
import { test } from 'node:test'
import { existsSync, mkdtempSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { crc32, deflateRawSync } from 'node:zlib'
import {
  readModelZip, safeId, validateBottom, validateIdleFrame, validateIdleFrameHeader, validateTimelines, writeLibraryFile,
  type CastMetrics
} from './import-emote.ts'
import { prepareDriver } from './emote-driver.ts'
import { readPortraitManifest } from './adv-portraits.ts'
import fixture from '../tests/fixtures/config/assets/characters/v1-internal/manifest.json' with {type:'json'}

test('表情主轨仅对已核对的型号可用，公开清单只带语义词表', () => {
  const {portraits, binding} = readPortraitManifest(fixture)
  assert(binding)
  const {tracks, models} = binding
  assert.equal(readPortraitManifest({...fixture, expressionTracks:null}).binding, null)
  assert.throws(() => readPortraitManifest(portraits), /缺少立绘表情映射/)
  assert.throws(
    () => readPortraitManifest(Object.assign(Object.create({ expressionTracks: null }), portraits)),
    /缺少立绘表情映射/
  )
  assert.equal(models.chocola, 'chocola-test')
  assert.equal(tracks[portraits.expressions.neutral], '通常_待機')
  assert.equal(tracks.smile, '笑み')
  assert.equal(portraits.expressions.labels.smile, '微笑')
  assert(!('expressionTracks' in portraits))
  const invalid: ((p: typeof fixture) => void)[] = [
    p => p.expressions.neutral = 'unknown',
    p => p.expressions.labels.smile = '   ',
    p => p.expressions.labels.smile = '\ufeff微笑',
    p => p.expressions.labels.smile = '微笑\ufeff',
    p => p.expressions.labels.smile = '𠮷'.repeat(129),
    p => p.expressionTracks.models.chocola = 'vanilla-test',
    p => p.expressionTracks.models.chocola = 'chocola-../sample',
    p => p.expressionTracks.tracks.smile = '通常_待機',
    p => p.expressionTracks.tracks.smile = '\ufeff笑み',
    p => p.expressionTracks.tracks.smile = '笑み\ufeff',
    p => p.expressionTracks.tracks.smile = 'a'.repeat(129),
    p => Reflect.deleteProperty(p.expressionTracks.tracks, 'sad'),
    p => Object.assign(p.expressionTracks.tracks, {unknown:'a'}),
  ]
  for (const change of invalid) {
    const data = structuredClone(fixture)
    change(data)
    assert.throws(() => readPortraitManifest(data), /立绘/)
  }
})

test('安装前按实际输出字节检查压缩型号、驱动和 UTF-8 清单，越界不写入', t => {
  const dir = mkdtempSync(join(tmpdir(), 'nekos-emote-test-'))
  t.after(() => rmSync(dir, {recursive:true, force:true}))
  const mib = 1024 * 1024
  for (const kind of ['manifest', 'driver', 'model'] as const) {
    const path = join(dir, kind)
    const size = (kind === 'model' ? 32 : 2) * mib
    const payload = kind === 'model' ? Buffer.alloc(size) : '甲'.repeat(Math.floor(size / 3)) + 'x'.repeat(size % 3)
    const larger = typeof payload === 'string' ? payload + 'x' : Buffer.alloc(size + 1)
    assert.throws(() => writeLibraryFile(path, kind, larger), /待机文件大小无效/)
    assert.equal(existsSync(path), false)
    writeLibraryFile(path, kind, payload)
    assert.equal(statSync(path).size, size)
  }
})

test('时间轴长度按 Unicode 码点计数，拒绝孤立代理项', () => {
  const main = '𠮷'.repeat(128)
  assert.equal(validateTimelines({ main, waiting: 'loop' }).main, main)
  for (const suffix of [main + '𠮷', '\ud800']) {
    assert.throws(() => validateTimelines({ main: suffix, waiting: 'loop' }), /时间轴名称无效/)
  }
})

// A synthetic, single-entry archive. No dependency on the private library.
function archive(id: string, model: Buffer) {
  const name = Buffer.from(id + '.pure.psb')
  const packed = deflateRawSync(model)
  const local = Buffer.alloc(30)
  local.writeUInt32LE(0x04034b50)
  local.writeUInt16LE(8, 8)
  local.writeUInt32LE(crc32(model), 14)
  local.writeUInt32LE(packed.length, 18)
  local.writeUInt32LE(model.length, 22)
  local.writeUInt16LE(name.length, 26)
  const central = Buffer.alloc(46)
  central.writeUInt32LE(0x02014b50)
  local.copy(central, 6, 4, 28)
  const end = Buffer.alloc(22)
  end.writeUInt32LE(0x06054b50)
  end.writeUInt32LE(0x10001, 8)
  end.writeUInt32LE(central.length + name.length, 12)
  end.writeUInt32LE(local.length + name.length + packed.length, 16)
  return Buffer.concat([local, name, packed, central, name, end])
}

test('导入仅接受单个同名 PSB，验证文件头、ZIP 长度、校验和与目录', () => {
  const model = Buffer.alloc(64)
  model.write('PSB\0')
  model.writeUInt32LE(4, 4)
  const zip = archive('sample', model)
  assert.deepEqual(readModelZip(zip, 'sample'), model)
  assert.throws(() => readModelZip(zip, 'other'))
  assert.throws(() => readModelZip(archive('sample', Buffer.alloc(64)), 'sample'))
  assert.throws(() => readModelZip(zip.subarray(1), 'sample'))
  for (const offset of [6, 14, 18, 22, 26, 30, zip.length - 23, zip.length - 14, zip.length - 6]) {
    const broken = Buffer.from(zip)
    broken[offset] ^= 1
    assert.throws(() => readModelZip(broken, 'sample'))
  }
  const badCrc = Buffer.from(zip)
  badCrc[14] ^= 1
  badCrc[badCrc.readUInt32LE(zip.length - 6) + 16] ^= 1
  assert.throws(() => readModelZip(badCrc, 'sample'))
})

test('禁止目录跳转和未确认版本的可执行驱动', () => {
  assert.equal(safeId('sample-uniform-a'), 'sample-uniform-a')
  for (const id of ['../other', 'a/../b', 'A', 'a.b', 'a:b', '', 'a\\b']) assert.throws(() => safeId(id))
  assert.throws(() => prepareDriver('document.body.remove()'), /版本不匹配/)
})

test('校验待机时间轴名称与字段边界', () => {
  assert.deepEqual(
    validateTimelines({ main: '平常', waiting: '差分用_waiting_loop' }),
    { main: '平常', waiting: '差分用_waiting_loop' },
  )
  assert.deepEqual(
    validateTimelines({ main: 'a'.repeat(128), waiting: 'あ'.repeat(128) }),
    { main: 'a'.repeat(128), waiting: 'あ'.repeat(128) },
  )
  for (const bad of [
    null,
    [],
    { main: '平常' },
    { main: '平常', waiting: 'loop', extra: 'x' },
    { main: '', waiting: 'loop' },
    { main: ' 平常', waiting: 'loop' },
    { main: '平常 ', waiting: 'loop' },
    { main: '\ufeff平常', waiting: 'loop' },
    { main: '平常\ufeff', waiting: 'loop' },
    { main: '   ', waiting: 'loop' },
    { main: 'a'.repeat(129), waiting: 'loop' },
    { main: '平常', waiting: 'あ'.repeat(129) },
    { main: '平\n常', waiting: 'loop' },
    { main: '平常', waiting: 'loop\r' },
    { main: '平常', waiting: 'loop\t' },
    { main: '平常\0', waiting: 'loop' },
    { main: '平常', waiting: 'loop\x1b' },
    { main: '平常', waiting: 'loop\x7f' },
    { main: '平常', waiting: 'loop\u0085' },
    { main: 123, waiting: 'loop' },
  ]) {
    assert.throws(() => validateTimelines(bad))
  }
})

test('校验待机画布下界满足锚点、画布高度与渐隐边约束', () => {
  const cast: CastMetrics = {
    canvas: { width: 2400, height: 3600 },
    lenses: { solo: { anchorY: 176 }, near: { anchorY: 370 } },
    actors: [
      { id: 'chocola' },
      { id: 'maple', pairFrame: { anchorY: 246 } },
      { id: 'shigure', nearFrame: { anchorY: 522 } },
    ],
  }
  assert.equal(validateBottom(2600, cast), 2600)
  assert.equal(validateBottom(523, cast), 523)
  assert.equal(validateBottom(3600, cast), 3600)
  for (const bad of [522, 370, 0, -1, 3601, 2600.5, Number.NaN, Number.POSITIVE_INFINITY, '2600']) {
    assert.throws(() => validateBottom(bad, cast))
  }

  const pairAnchorCast: CastMetrics = {
    canvas: { width: 2400, height: 3600 },
    lenses: { solo: { anchorY: 176 } },
    actors: [{ id: 'maple', pairFrame: { anchorY: 400 } }],
  }
  assert.throws(() => validateBottom(400, pairAnchorCast))
  assert.equal(validateBottom(401, pairAnchorCast), 401)

  const lowAnchorCast: CastMetrics = {
    canvas: { width: 1000, height: 1000 },
    lenses: { solo: { anchorY: 50 } },
    actors: [{ id: 'chocola' }],
  }
  assert.throws(() => validateBottom(70, lowAnchorCast))
  assert.equal(validateBottom(71, lowAnchorCast), 71)
})

test('校验待机定位映射与型号归属边界', () => {
  const canvas = { width: 2400, height: 3600 }
  const models = {
    'chocola-maid': { character: 'chocola' },
    'vanilla-maid': { character: 'vanilla' },
    'chocola-mismatch': { character: 'vanilla' },
  }
  assert.deepEqual(
    validateIdleFrame('chocola', { model: 'chocola-maid', eyeX: 1200, eyeY: 716, scale: 1.33 }, models, canvas),
    { model: 'chocola-maid', eyeX: 1200, eyeY: 716, scale: 1.33 },
  )
  assert.deepEqual(
    validateIdleFrame('chocola', { model: 'chocola-maid', eyeX: 2400, eyeY: 3600, scale: 0.01 }, models, canvas),
    { model: 'chocola-maid', eyeX: 2400, eyeY: 3600, scale: 0.01 },
  )
  assert.deepEqual(
    validateIdleFrame('chocola', { model: 'chocola-maid', eyeX: 0.001, eyeY: 0.001, scale: 20 }, models, canvas),
    { model: 'chocola-maid', eyeX: 0.001, eyeY: 0.001, scale: 20 },
  )
  for (const bad of [
    null,
    { model: 'chocola-maid', eyeX: 1200, eyeY: 716 },
    { model: 'chocola-maid', eyeX: 1200, eyeY: 716, scale: 1.33, extra: 1 },
    { model: 'vanilla-maid', eyeX: 1200, eyeY: 716, scale: 1.33 },
    { model: 'chocola', eyeX: 1200, eyeY: 716, scale: 1.33 },
    { model: 'chocola-missing', eyeX: 1200, eyeY: 716, scale: 1.33 },
    { model: 'chocola-mismatch', eyeX: 1200, eyeY: 716, scale: 1.33 },
    { model: 'chocola-Maid', eyeX: 1200, eyeY: 716, scale: 1.33 },
    { model: 'chocola-maid', eyeX: 0, eyeY: 716, scale: 1.33 },
    { model: 'chocola-maid', eyeX: -1, eyeY: 716, scale: 1.33 },
    { model: 'chocola-maid', eyeX: 2400.1, eyeY: 716, scale: 1.33 },
    { model: 'chocola-maid', eyeX: Number.NaN, eyeY: 716, scale: 1.33 },
    { model: 'chocola-maid', eyeX: 1200, eyeY: 0, scale: 1.33 },
    { model: 'chocola-maid', eyeX: 1200, eyeY: 3600.1, scale: 1.33 },
    { model: 'chocola-maid', eyeX: 1200, eyeY: Number.POSITIVE_INFINITY, scale: 1.33 },
    { model: 'chocola-maid', eyeX: 1200, eyeY: 716, scale: 0.009 },
    { model: 'chocola-maid', eyeX: 1200, eyeY: 716, scale: 20.01 },
    { model: 'chocola-maid', eyeX: 1200, eyeY: 716, scale: Number.NaN },
  ]) {
    assert.throws(() => validateIdleFrame('chocola', bad, models, canvas))
  }
})

test('导入前按 ASCII 转义后的 x-nekos-idle-frame 字节预算校验响应头上限', () => {
  const timelines = { main: '通常_待機', waiting: '目パチ🐱' }
  const header = validateIdleFrameHeader(
    'chocola',
    { eyeX: 600, eyeY: 400, scale: 1.2 },
    timelines,
    { smile: '笑み', neutral: '通常_待機' },
  )
  assert.match(header, /^[\x20-\x7e]+$/)
  assert(header.includes('"eyeX":600.0,"eyeY":400.0,"scale":1.2'))
  assert(header.includes('\\u901a\\u5e38'))
  assert(header.includes('\\ud83d\\udc31'))
  assert(header.indexOf('"neutral"') < header.indexOf('"smile"'))

  const tracks: Record<string, string> = { neutral: '通常_待機' }
  for (let i = 0; i < 60; i++) {
    const id = 'e' + String(i).padStart(2, '0')
    tracks[id] = 't' + String(i).padStart(2, '0') + '_' + 'a'.repeat(120)
  }
  const baseHeader = validateIdleFrameHeader(
    'chocola',
    { eyeX: 600, eyeY: 400, scale: 1.2 },
    { main: '通常_待機', waiting: 'loop' },
    tracks,
  )
  const pad = 8192 - Buffer.byteLength(baseHeader, 'utf8')
  assert(pad > 12 && pad <= 128)
  tracks.pad = 'p'.repeat(pad - ',"pad":""'.length)
  const exact = validateIdleFrameHeader(
    'chocola',
    { eyeX: 600, eyeY: 400, scale: 1.2 },
    { main: '通常_待機', waiting: 'loop' },
    tracks,
  )
  assert.equal(Buffer.byteLength(exact, 'utf8'), 8192)
  tracks.pad += 'p'
  assert.throws(
    () => validateIdleFrameHeader(
      'chocola',
      { eyeX: 600, eyeY: 400, scale: 1.2 },
      { main: '通常_待機', waiting: 'loop' },
      tracks,
    ),
    /8193 > 8192/,
  )
})
