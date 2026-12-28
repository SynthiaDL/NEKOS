import assert from 'node:assert/strict'
import { test } from 'node:test'
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { registerHooks } from 'node:module'
import { tmpdir } from 'node:os'
import { dirname, join, relative, resolve } from 'node:path'
import { crc32, deflateRawSync, gunzipSync, gzipSync } from 'node:zlib'
import {
  checkTextureOnlyOverride, readModelZip, safeId, validateBottom, validateEmoteSettings,
  validateIdleFrame, validateIdleFrameHeader, validateOverrideManifest, validateTimelines,
  writeLibraryFile, type CastMetrics
} from './import-emote.ts'
import { planEars, readEarDonors } from './emote-ears.ts'
import { planExpressions } from './emote-retime.ts'
import { integrity, prepareDriver } from './emote-driver.ts'
import { readPortraitManifest } from './adv-portraits.ts'
import { earGrid, syntheticEarPsb, syntheticPsb } from './fixtures/emote-psb.ts'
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
    p => Reflect.deleteProperty(p.expressions, 'overrides'),
    p => Object.assign(p.expressions.overrides, { ghost: { smile: '别样微笑' } }),
    p => Object.assign(p.expressions.overrides, { chocola: {} }),
    p => Object.assign(p.expressions.overrides, { chocola: { missing: '未知表情' } }),
    p => Object.assign(p.expressions.overrides, { chocola: { smile: '微笑' } }),
    p => Object.assign(p.expressions.overrides, { chocola: { smile: '𠮷'.repeat(129) } }),
    p => p.expressionTracks.models.chocola = 'vanilla-test',
    p => p.expressionTracks.models.chocola = 'chocola-../sample',
    p => p.expressionTracks.lifts[0].actors.pop(),
    p => p.expressionTracks.lifts[0].actors.push('vanilla'),
    p => p.expressionTracks.lifts[0].actors[0] = 'unknown',
    p => p.expressionTracks.lifts.push({actors: [], motion: p.expressionTracks.lifts[0].motion}),
    p => p.expressionTracks.lifts[0].motion.timeline = '笑み',
    p => p.expressionTracks.lifts[0].motion.timeline = ' ',
    p => p.expressionTracks.lifts[0].motion.fallbackFrames = 1,
    p => p.expressionTracks.lifts[0].motion.fallbackFrames = 256,
    p => p.expressionTracks.lifts[0].motion.fallbackHeight = 0,
    p => p.expressionTracks.lifts[0].motion.fallbackHeight = 31,
    p => Object.assign(p.expressionTracks.lifts[0].motion, {extra: 1}),
    p => p.expressionTracks.lifts[0].motion = Object.assign(Object.create(p.expressionTracks.lifts[0].motion), {a: 1, b: 2, c: 3}),
    p => p.expressionTracks.tracks.smile = '通常_待機',
    p => p.expressionTracks.tracks.smile = '\ufeff笑み',
    p => p.expressionTracks.tracks.smile = '笑み\ufeff',
    p => p.expressionTracks.tracks.smile = 'a'.repeat(129),
    p => Reflect.deleteProperty(p.expressionTracks.tracks, 'sad'),
    p => Object.assign(p.expressionTracks.tracks, {unknown:'a'}),
    p => Reflect.deleteProperty(p.expressions, 'eyes'),
    p => Object.assign(p.expressions.eyes.labels, { unused_eye: '未使用眼型' }),
    p => Object.assign(p.expressions.eyes.actors, { ghost: ['circle_eyes'] }),
    p => p.expressions.eyes.actors.chocola = ['circle_eyes', 'circle_eyes'],
    p => Object.assign(p.expressions.eyes.overrides, { vanilla: { star_eyes: '越权覆写' } }),
    p => Object.assign(p.expressions.eyes.overrides, { vanilla: { circle_eyes: '空心圆眼' } }),
    p => Reflect.deleteProperty(p.expressionTracks, 'eyes'),
    p => p.expressionTracks.eyes.chocola.star_eyes = 30,
    p => p.expressionTracks.eyes.chocola.star_eyes = 38,
    p => Reflect.deleteProperty(p.expressionTracks.eyes.chocola, 'star_eyes'),
    p => Object.assign(p.expressionTracks.eyes, { azuki: { circle_eyes: 30 } }),
  ]
  for (const change of invalid) {
    const data = structuredClone(fixture)
    change(data)
    assert.throws(() => readPortraitManifest(data), /立绘/)
  }
})

test('微跳按绑定解析到每个型号，拒绝重复分组、无效曲线、等待冲突与错误归因漂移', () => {
  const native = fixture.expressionTracks.lifts[0]
  const packet = (actors: string[], heightsMilli: number[]) => ({...fixture,
    expressionTracks: {...fixture.expressionTracks, lifts: [
      {...native, actors: native.actors.slice(1)}, {actors, motion: {heightsMilli}}
    ]}
  })
  const heights = [0, 2500, 1000, 0, 0]
  const mixed = packet(['chocola'], heights)
  const {binding} = readPortraitManifest(mixed)
  assert.deepEqual(binding?.lifts.get('chocola'), {heightsMilli: heights})
  assert.deepEqual(binding?.lifts.get('vanilla'), native.motion)
  assert.throws(() => readPortraitManifest(packet(['vanilla', 'chocola'], heights)), /微跳角色/)
  assert.throws(() => readPortraitManifest(packet(['chocola'], [0, 8, 2, 4, 0])), /微跳动作/)

  // Missing models must report the models/tracks/eyes check rather than blaming lifts.
  const missingModel = structuredClone(mixed)
  assert(Reflect.deleteProperty(missingModel.expressionTracks.models, 'chocola'))
  assert.throws(() => readPortraitManifest(missingModel), /型号、表情主轨或特殊眼型映射无效/)

  // Inherited prototype `timeline` on a curve lift must not be treated as a native track.
  const protoCurve = Object.assign(Object.create({timeline: fixture.expressionTracks.tracks.smile}), {heightsMilli: heights})
  const withProto = {...fixture, expressionTracks: {...fixture.expressionTracks, lifts: [
    {...native, actors: native.actors.slice(1)}, {actors: ['chocola'], motion: protoCurve}
  ]}}
  assert.deepEqual(readPortraitManifest(withProto).binding?.lifts.get('chocola'), {heightsMilli: heights})

  // Mixed Curve + Native cast rejects `waiting` colliding with a native lift timeline.
  const {models} = fixture.expressionTracks
  const idle = Object.fromEntries(Object.entries(models).map(([actor, model]) =>
    [actor, {model, eyeX: 500, eyeY: 400, scale: 1.2}]))
  const webModels = new Set(Object.entries(models).filter(([actor]) => actor !== 'shigure').map(([, model]) => model))
  const settings = {idle, ears: {}, bottom: 1700, waiting: '等待差分', shigure: {test: '制服a'}}
  assert.equal(Object.keys(validateEmoteSettings(settings, mixed, webModels).idle).length, 8)
  assert.throws(
    () => validateEmoteSettings({...settings, waiting: native.motion.timeline}, mixed, webModels),
    /等待差分与微跳主轨重复/,
  )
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

// Scope the SDK, PsBuild and rename failure fixtures to this import.
async function fixtureImporter(): Promise<typeof import('./import-emote.ts')> {
  const url = new URL('./import-emote.ts?installation-test', import.meta.url).href
  const tools = new URL('./fixtures/emote-tools.ts', import.meta.url).href
  const hooks = registerHooks({
    resolve(specifier, context, next) {
      if (context.parentURL === url && ['./emote-driver.ts', 'node:child_process', 'node:fs'].includes(specifier)) {
        return {url: tools, shortCircuit: true}
      }
      return next(specifier, context)
    },
  })
  try {
    return await import(url)
  } finally {
    hooks.deregister()
  }
}

function snapshot(dir: string) {
  const files = readdirSync(dir, {recursive: true, withFileTypes: true}).filter(entry => entry.isFile())
  return new Map(files.map(entry => {
    const file = join(entry.parentPath, entry.name)
    return [relative(dir, file), readFileSync(file)]
  }))
}

test('整库重装从两路原件生成副本，支持可选自定义覆盖，失败时不动安装库和备份', async t => {
  const {install} = await fixtureImporter()
  t.mock.method(console, 'log', () => {})
  const root = mkdtempSync(join(tmpdir(), 'nekos-emote-install-'))
  t.after(() => rmSync(root, {recursive: true, force: true}))
  const content = join(root, 'content/nekopara'), worklog = join(root, 'worklog')
  const web = join(root, 'web'), extra = join(root, 'extra'), dest = join(root, 'installed')
  const options = {root, web, extra, dest, compiler: join(root, 'PsBuild.exe')}
  const put = (path: string, data: string | Buffer) => {
    mkdirSync(dirname(path), {recursive: true})
    writeFileSync(path, data)
  }
  const {models, tracks} = fixture.expressionTracks
  const waiting = '等待差分'
  const trackNames = Object.values(tracks)
  const source = syntheticPsb(trackNames, waiting)
  const expected = syntheticPsb(trackNames, waiting, 25)
  const donorL = earGrid(1.1), donorR = earGrid(2.2)
  const donorSource = syntheticEarPsb(trackNames, waiting, {
    L: [0, 10, 11, 21, 31].map(time => ({time, bp: time === 0 ? earGrid(0.1) : donorL})),
    R: [0, 10, 11, 21, 31].map(time => ({time, bp: time === 0 ? earGrid(0.2) : donorR})),
  })
  const donorExpected = syntheticEarPsb(trackNames, waiting, {
    L: [0, 10, 11, 21, 31].map(time => ({time, bp: time === 0 ? earGrid(0.1) : donorL})),
    R: [0, 10, 11, 21, 31].map(time => ({time, bp: time === 0 ? earGrid(0.2) : donorR})),
  }, 25)
  const sharedTargetSource = syntheticEarPsb(trackNames, waiting, {
    L: [
      {time: 0, bp: earGrid(0.5)},
      {time: 10, bp: earGrid(3.1, true)}, {time: 11, bp: earGrid(3.2, true)},
      {time: 21, bp: earGrid(3.3, true)}, {time: 31, bp: earGrid(3.4, true)},
    ],
    R: [
      {time: 0, bp: earGrid(0.6)},
      {time: 10, bp: earGrid(4.1, true)}, {time: 11, bp: earGrid(4.2, true)},
      {time: 21, bp: earGrid(4.3, true)}, {time: 31, bp: earGrid(4.4, true)},
    ],
  })
  const cin10L = earGrid(5.1), cin10R = earGrid(6.1)
  const cinnamonSource = syntheticEarPsb(trackNames, waiting, {
    L: [{time: 0, bp: earGrid(5.0)}, {time: 10, bp: cin10L}, {time: 11, bp: cin10L}, {time: 21, bp: earGrid(5.9, true)}, {time: 31, bp: cin10L}],
    R: [{time: 0, bp: earGrid(6.0)}, {time: 10, bp: cin10R}, {time: 11, bp: cin10R}, {time: 21, bp: earGrid(6.9, true)}, {time: 31, bp: cin10R}],
  })
  const map0L = earGrid(7.0), map0R = earGrid(8.0)
  const mapleSource = syntheticEarPsb(trackNames, waiting, {
    L: [{time: 0, bp: map0L}, {time: 10, bp: earGrid(7.1)}, {time: 11, bp: earGrid(7.2)}, {time: 21, bp: earGrid(7.3)}, {time: 31, bp: earGrid(7.4)}],
    R: [{time: 0, bp: map0R}, {time: 10, bp: earGrid(8.1)}, {time: 11, bp: earGrid(8.2)}, {time: 21, bp: earGrid(8.3)}, {time: 31, bp: earGrid(8.4)}],
  })
  const ears = {
    [models.chocola]: {donors: [models.azuki, models.coconut], times: [10, 11, 21, 31]},
    [models.vanilla]: {donors: [models.azuki, models.coconut], times: [10, 11, 21, 31]},
    [models.cinnamon]: {sourceTime: 10, consistentTimes: [11, 31], times: [21]},
    [models.maple]: {sourceTime: 0, consistentTimes: [], times: [10, 11, 21, 31]},
  }
  const idle = Object.fromEntries(Object.entries(models).map(([actor, model]) =>
    [actor, {model, eyeX: 500, eyeY: 400, scale: 1.2}]))
  const shigure = {test: '制服a', 'test-b': '制服b'}
  const settingsPath = join(content, 'authoring/emote.json')
  put(join(content, 'assets/characters/v1/manifest.json'), JSON.stringify(fixture))
  put(settingsPath, JSON.stringify({idle, ears, bottom: 1700, waiting, shigure}))
  const catalog = Object.fromEntries(Object.entries(models).filter(([id]) => id !== 'shigure')
    .map(([character, model]) => [model, {character, costume: 'test', variants: [] as string[]}]))
  catalog['chocola-test-b'] = {character: 'chocola', costume: 'test', variants: ['b']}
  const catalogPath = join(web, 'config/model-catalog.json')
  put(catalogPath, JSON.stringify(catalog))
  put(join(web, 'config/model-presentation.json'), JSON.stringify({[models.chocola]: {cutoffY: 42}}))
  put(join(web, 'driver/FreeMoteDriver.js'), 'driver fixture')
  put(join(web, 'LICENSE'), 'license')
  put(join(web, 'readme.md'), 'notice')
  const zip = (id: string) => join(web, 'data', id + '.pure.psb.zip')
  const modelSource = (model: string) => {
    if (model === models.azuki || model === models.coconut) return donorSource
    if (model === models.chocola || model === models.vanilla) return sharedTargetSource
    if (model === models.cinnamon) return cinnamonSource
    if (model === models.maple) return mapleSource
    return source
  }
  for (const model of Object.keys(catalog)) put(zip(model), archive(model, modelSource(model)))
  const extraFile = (part: string) => join(extra, 'e-mote時雨' + part + '.psb')
  const raw = Buffer.concat([Buffer.from('raw:'), source])
  for (const part of Object.values(shigure)) put(extraFile(part), raw)
  const originals = [snapshot(web), snapshot(extra)]

  install(options)
  const library = snapshot(dest)
  const manifest = JSON.parse(readFileSync(join(dest, 'manifest.json'), 'utf8'))
  assert.deepEqual(manifest.idle, idle)
  assert.deepEqual(manifest.timelines, {main: tracks.neutral, waiting})
  assert.equal(manifest.models[models.chocola].cutoffY, 42)
  assert.equal(manifest.models[models.chocola].source, 'NekoWebShow')
  assert.equal(manifest.models[models.shigure].source, 'Extra')
  const readModel = (actor: string, id: string) =>
    gunzipSync(readFileSync(join(dest, 'characters', actor, id + '.psb.gz')))
  const expectedDonor = readEarDonors([{id: models.azuki, bytes: donorSource}, {id: models.coconut, bytes: donorSource}], [10, 11, 21, 31])
  const alignAndRetime = (id: string, input: Buffer, rule: Parameters<typeof planEars>[2], donor?: ReturnType<typeof readEarDonors>) => {
    const aligned = planEars(id, input, rule, donor).build()
    return planExpressions(id, aligned, trackNames, waiting).build()
  }
  const expectedInstalled: Record<string, Buffer> = {
    [models.azuki]: donorExpected,
    [models.coconut]: donorExpected,
    [models.chocola]: alignAndRetime(models.chocola, sharedTargetSource, {kind: 'donors', donors: [models.azuki, models.coconut], times: [10, 11, 21, 31]}, expectedDonor),
    [models.vanilla]: alignAndRetime(models.vanilla, sharedTargetSource, {kind: 'donors', donors: [models.azuki, models.coconut], times: [10, 11, 21, 31]}, expectedDonor),
    [models.cinnamon]: alignAndRetime(models.cinnamon, cinnamonSource, {kind: 'self', sourceTime: 10, consistentTimes: [11, 31], times: [21]}),
    [models.maple]: alignAndRetime(models.maple, mapleSource, {kind: 'self', sourceTime: 0, consistentTimes: [], times: [10, 11, 21, 31]}),
    [models.fraise]: expected,
    [models.shigure]: expected,
  }
  for (const [actor, id] of Object.entries(models)) {
    const installed = readModel(actor, id)
    assert.equal(manifest.models[id].size, installed.length)
    assert.deepEqual(installed, expectedInstalled[id])
  }
  assert.deepEqual(readModel('chocola', 'chocola-test-b'), source)
  assert.deepEqual(readModel('shigure', 'shigure-test-b'), source)
  install(options)
  assert.deepEqual([snapshot(web), snapshot(extra)], originals)
  const backups = readdirSync(worklog)
  assert.equal(backups.length, 1)
  assert.match(backups[0], /^emote-previous-/)
  function unchanged() {
    assert.deepEqual(snapshot(dest), library)
    assert.deepEqual(readdirSync(worklog), backups)
    assert.deepEqual(snapshot(join(worklog, backups[0], 'nekopara')), library)
  }
  unchanged()
  function reject(path: string, bad: string | Buffer, reason: RegExp) {
    const original = readFileSync(path)
    put(path, bad)
    assert.throws(() => install(options), reason)
    put(path, original)
    unchanged()
  }
  reject(settingsPath, JSON.stringify({idle, ears, bottom: 1700, waiting, shigure, extra: 1}), /待机配置无效/)
  const missing = structuredClone(catalog)
  assert(Reflect.deleteProperty(missing, models.chocola))
  reject(catalogPath, JSON.stringify(missing), /缺少已核对的待机型号 chocola-test/)
  reject(zip(models.fraise), archive(models.fraise, expected), /fraise-test.*25/)
  reject(zip(models.azuki), archive(models.azuki, sharedTargetSource), /耳形供体.*不一致/)
  reject(zip(models.chocola), archive(models.chocola, donorSource), /chocola-test.*已与目标一致/)
  reject(extraFile(shigure.test), raw.subarray(0, -1), /shigure-test.*PSB.*resource/)
  reject(extraFile(shigure.test), 'broken', /fixture port failed/)
  reject(extraFile(shigure.test), 'raw:oversize', /文件无效 .*test\.ems\.psb/)

  // Reject missing, tampered, no-op or structurally mismatched overrides before replacing the library.
  const overrides = join(root, 'overrides')
  assert.throws(() => install({...options, overrides: '   '}), /覆盖目录无效/)
  assert.throws(() => install({...options, overrides}), /ENOENT/)
  const fraiseTexture = Buffer.from(source)
  fraiseTexture[fraiseTexture.length - 1] ^= 0x55
  const fraiseGz = gzipSync(fraiseTexture)
  const shigureTexture = Buffer.from(source)
  shigureTexture[shigureTexture.length - 1] ^= 0x22
  const variantTexture = Buffer.from(source)
  variantTexture[variantTexture.length - 1] ^= 0x11
  put(join(overrides, 'fraise-custom.psb.gz'), fraiseGz)
  put(join(overrides, 'shigure-custom.psb'), shigureTexture)
  put(join(overrides, 'chocola-b-custom.psb'), variantTexture)
  const overrideManifest = {
    version: 1,
    pack: 'nekopara',
    models: {
      [models.fraise]: {
        file: 'fraise-custom.psb.gz',
        sha384: integrity(fraiseGz),
        mode: 'texture_only',
        variant: 'classic',
        source: 'NekoWebShow / Fraise local texture revision',
      },
      [models.shigure]: {
        file: 'shigure-custom.psb',
        sha384: integrity(shigureTexture),
        mode: 'texture_only',
        variant: null,
        source: 'Extra / Shigure local texture revision',
      },
      'chocola-test-b': {
        file: 'chocola-b-custom.psb',
        sha384: integrity(variantTexture),
        mode: 'texture_only',
        variant: 'b',
        source: 'NekoWebShow / Chocola variant local texture',
      },
    },
  }
  const overrideManifestPath = join(overrides, 'manifest.json')
  put(overrideManifestPath, JSON.stringify({...overrideManifest, models: {
    [models.fraise]: {...overrideManifest.models[models.fraise], sha384: '0'.repeat(96)},
  }}))
  assert.throws(() => install({...options, overrides}), /完整性校验失败/)
  unchanged()
  const badRetimedGz = gzipSync(expected)
  put(join(overrides, 'retimed.psb.gz'), badRetimedGz)
  put(overrideManifestPath, JSON.stringify({...overrideManifest, models: {
    [models.fraise]: {...overrideManifest.models[models.fraise], file: 'retimed.psb.gz', sha384: integrity(badRetimedGz)},
  }}))
  assert.throws(() => install({...options, overrides}), /与上游型号结构不符/)
  unchanged()
  const noopGz = gzipSync(source)
  put(join(overrides, 'noop.psb.gz'), noopGz)
  put(overrideManifestPath, JSON.stringify({...overrideManifest, models: {
    [models.fraise]: {...overrideManifest.models[models.fraise], file: 'noop.psb.gz', sha384: integrity(noopGz)},
  }}))
  assert.throws(() => install({...options, overrides}), /与上游型号完全相同/)
  unchanged()

  // Fail after the old library has already been moved out of the way.
  put(join(root, 'fail-publication'), 'once')
  assert.throws(() => install(options), /fixture publication failed/)
  unchanged()
  rmSync(join(root, 'fail-publication'))

  // Valid overrides apply to WebShow, Shigure and non-idle variants, and record sources.
  put(overrideManifestPath, JSON.stringify(overrideManifest))
  install({...options, overrides})
  const updatedManifest = JSON.parse(readFileSync(join(dest, 'manifest.json'), 'utf8'))
  assert.deepEqual(updatedManifest.models[models.fraise].variants, ['classic'])
  assert.equal(updatedManifest.models[models.fraise].source, 'NekoWebShow / Fraise local texture revision')
  assert.equal(updatedManifest.models[models.shigure].source, 'Extra / Shigure local texture revision')
  assert.deepEqual(updatedManifest.models['chocola-test-b'].variants, ['b'])
  assert.deepEqual(readModel('fraise', models.fraise), planExpressions(models.fraise, fraiseTexture, trackNames, waiting).build())
  assert.deepEqual(readModel('shigure', models.shigure), planExpressions(models.shigure, shigureTexture, trackNames, waiting).build())
  assert.deepEqual(readModel('chocola', 'chocola-test-b'), variantTexture)
  const sourcesText = readFileSync(join(dest, 'notices/sources.txt'), 'utf8')
  assert(sourcesText.includes(`Local override (${models.fraise}): NekoWebShow / Fraise local texture revision`))
  assert(sourcesText.includes(`Local override (${models.shigure}): Extra / Shigure local texture revision`))
  assert.deepEqual([snapshot(web), snapshot(extra)], originals)
})

test('校验自定义美术覆盖清单边界与 texture_only 结构守卫', () => {
  const known = new Set(['fraise-maid-a', 'shigure-maid-a'])
  const sha = 'a'.repeat(96)
  const valid = {
    version: 1,
    pack: 'nekopara',
    models: {
      'fraise-maid-a': {
        file: 'fraise-classic.psb.gz',
        sha384: sha,
        mode: 'texture_only',
        variant: 'classic',
        source: 'local revision',
      },
      'shigure-maid-a': {
        file: 'shigure.psb',
        sha384: sha,
        mode: 'texture_only',
        variant: null,
        source: 'local shigure',
      },
    },
  }
  assert.deepEqual(validateOverrideManifest(valid, 'nekopara', known), valid.models)
  const entry = valid.models['fraise-maid-a']
  for (const bad of [
    null,
    [],
    {...valid, version: 2},
    {...valid, pack: 'other'},
    {...valid, extra: true},
    {...valid, models: {}},
    {...valid, models: {'unknown-a': entry}},
    {...valid, models: {'fraise-maid-a': {...entry, extra: 1}}},
    {...valid, models: {'fraise-maid-a': {...entry, file: '../escape.psb.gz'}}},
    {...valid, models: {'fraise-maid-a': {...entry, file: 'sub/a.psb.gz'}}},
    {...valid, models: {'fraise-maid-a': {...entry, file: 'a..b.psb.gz'}}},
    {...valid, models: {'fraise-maid-a': {...entry, file: 'fraise.zip'}}},
    {...valid, models: {'fraise-maid-a': {...entry, sha384: 'A'.repeat(96)}}},
    {...valid, models: {'fraise-maid-a': {...entry, sha384: 'a'.repeat(95)}}},
    {...valid, models: {'fraise-maid-a': {...entry, mode: 'full_psb'}}},
    {...valid, models: {'fraise-maid-a': {...entry, variant: ''}}},
    {...valid, models: {'fraise-maid-a': {...entry, variant: 'Bad'}}},
    {...valid, models: {'fraise-maid-a': {...entry, source: '  spaced  '}}},
    {...valid, models: {'fraise-maid-a': {...entry, source: 'line1\nline2'}}},
    {...valid, models: {'fraise-maid-a': {...entry, source: ''}}},
  ]) {
    assert.throws(() => validateOverrideManifest(bad, 'nekopara', known), /覆盖|型号名无效/)
  }

  const base = syntheticPsb(['平常', '笑み'], '待机')
  const texOnly = Buffer.from(base)
  texOnly[texOnly.length - 1] ^= 1
  checkTextureOnlyOverride('fraise-maid-a', texOnly, base)
  assert.throws(() => checkTextureOnlyOverride('fraise-maid-a', base, base), /完全相同/)
  assert.throws(() => checkTextureOnlyOverride('fraise-maid-a', syntheticPsb(['平常', '笑み'], '待机', 25), base), /结构不符/)
  assert.throws(() => checkTextureOnlyOverride('fraise-maid-a', Buffer.concat([texOnly, Buffer.of(0)]), base), /结构不符/)
  assert.throws(() => checkTextureOnlyOverride('fraise-maid-a', Buffer.from('not-a-psb'), base), /PSB 校验失败/)
})

test('交付验收：仓库跟踪的 emote.json 与立绘清单一致且通过全部边界校验', () => {
  const repoRoot = resolve(import.meta.dirname, '..')
  const rawSettings = JSON.parse(readFileSync(join(repoRoot, 'content/nekopara/authoring/emote.json'), 'utf8'))
  const rawCast = JSON.parse(readFileSync(join(repoRoot, 'content/nekopara/assets/characters/v1/manifest.json'), 'utf8'))
  const {binding} = readPortraitManifest(rawCast)
  assert(binding)
  const webModels = new Set(Object.entries(binding.models)
    .filter(([actor]) => actor !== 'shigure')
    .map(([, model]) => model))
  const validated = validateEmoteSettings(rawSettings, rawCast, webModels)
  assert.equal(Object.keys(validated.idle).length, 8)
  assert.equal(binding.lifts.size, 8)
  assert.ok(Object.keys(validated.ears).length > 0)
  assert.throws(() => validateEmoteSettings({...rawSettings, unknownKey: 1}, rawCast, webModels), /待机配置无效/)
})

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
  const reviewed = 'chocola-maid'
  assert.deepEqual(
    validateIdleFrame('chocola', { model: 'chocola-maid', eyeX: 1200, eyeY: 716, scale: 1.33 }, reviewed, canvas),
    { model: 'chocola-maid', eyeX: 1200, eyeY: 716, scale: 1.33 },
  )
  assert.deepEqual(
    validateIdleFrame('chocola', { model: 'chocola-maid', eyeX: 2400, eyeY: 3600, scale: 0.01 }, reviewed, canvas),
    { model: 'chocola-maid', eyeX: 2400, eyeY: 3600, scale: 0.01 },
  )
  assert.deepEqual(
    validateIdleFrame('chocola', { model: 'chocola-maid', eyeX: 0.001, eyeY: 0.001, scale: 20 }, reviewed, canvas),
    { model: 'chocola-maid', eyeX: 0.001, eyeY: 0.001, scale: 20 },
  )
  for (const bad of [
    null,
    { model: 'chocola-maid', eyeX: 1200, eyeY: 716 },
    { model: 'chocola-maid', eyeX: 1200, eyeY: 716, scale: 1.33, extra: 1 },
    { model: 'vanilla-maid', eyeX: 1200, eyeY: 716, scale: 1.33 },
    { model: 'chocola', eyeX: 1200, eyeY: 716, scale: 1.33 },
    { model: 'chocola-maid-b', eyeX: 1200, eyeY: 716, scale: 1.33 },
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
    assert.throws(() => validateIdleFrame('chocola', bad, reviewed, canvas), /待机映射无效|型号名无效/)
  }
})

test('导入前按 ASCII 转义后的 x-nekos-idle-frame 字节预算校验响应头上限', () => {
  const lift = fixture.expressionTracks.lifts[0].motion
  const timelines = { main: '通常_待機', waiting: '目パチ🐱', lift }
  const header = validateIdleFrameHeader(
    'chocola',
    { eyeX: 600, eyeY: 400, scale: 1.2 },
    timelines,
    { smile: '笑み', neutral: '通常_待機' },
    { star_eyes: 34, circle_eyes: 30 },
  )
  assert.match(header, /^[\x20-\x7e]+$/)
  assert(header.includes('"eyeX":600.0,"eyeY":400.0,"scale":1.2'))
  assert(header.includes('\\u901a\\u5e38'))
  assert(header.includes('\\ud83d\\udc31'))
  assert(header.indexOf('"neutral"') < header.indexOf('"smile"'))
  assert(header.includes('"eyes":{"circle_eyes":30,"star_eyes":34}'))

  const tracks: Record<string, string> = { neutral: '通常_待機' }
  for (let i = 0; i < 60; i++) {
    const id = 'e' + String(i).padStart(2, '0')
    tracks[id] = 't' + String(i).padStart(2, '0') + '_' + 'a'.repeat(119)
  }
  const baseHeader = validateIdleFrameHeader(
    'chocola',
    { eyeX: 600, eyeY: 400, scale: 1.2 },
    { main: '通常_待機', waiting: 'loop', lift },
    tracks,
    {},
  )
  const pad = 8192 - Buffer.byteLength(baseHeader, 'utf8')
  assert(pad > 12 && pad <= 128)
  tracks.pad = 'p'.repeat(pad - ',"pad":""'.length)
  const exact = validateIdleFrameHeader(
    'chocola',
    { eyeX: 600, eyeY: 400, scale: 1.2 },
    { main: '通常_待機', waiting: 'loop', lift },
    tracks,
    {},
  )
  assert.equal(Buffer.byteLength(exact, 'utf8'), 8192)
  tracks.pad += 'p'
  assert.throws(
    () => validateIdleFrameHeader(
      'chocola',
      { eyeX: 600, eyeY: 400, scale: 1.2 },
      { main: '通常_待機', waiting: 'loop', lift },
      tracks,
      {},
    ),
    /8193 > 8192/,
  )
})
