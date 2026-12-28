// Offline NEKOPARA installation. Only the model payloads and the pinned
// FreeMote SDK enter the local library. Do not run upstream web scripts.
import {
  lstatSync, mkdirSync, mkdtempSync, readFileSync,
  renameSync, rmSync, writeFileSync
} from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { execFileSync } from 'node:child_process'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { crc32, gunzipSync, gzipSync, inflateRawSync } from 'node:zlib'
import { integrity, prepareDriver } from './emote-driver.ts'
import { planEars, readEarDonors, validateEarRules, type EarDonor, type EarRule } from './emote-ears.ts'
import { readPsb } from './emote-psb.ts'
import { planExpressions } from './emote-retime.ts'
import { readPortraitManifest } from './adv-portraits.ts'
import { isCurveLift, isTimelineName, MAX_FRAME_HEADER_BYTES, type Lift } from '../src/cli/repl/web/frontend/adv/idle-format.ts'

const pack = 'nekopara'
const root = resolve(import.meta.dirname, '..')
const defaultDest = join(root, '.nekos', 'emote', pack)
const defaultWeb = join(root, 'worklog', 'emote-sources', 'NekoWebShow')
const defaultExtra = join(root, 'worklog', 'emote-sources', 'NEKOPARA Collection Emote', 'vol_extra_emote')
const maxModel = 96 * 1024 * 1024
const fileLimits = { manifest: 2 * 1024 * 1024, driver: 2 * 1024 * 1024, model: 32 * 1024 * 1024 }
const safeOverrideFile = /^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}\.psb(?:\.gz)?$/
const sha384Hex = /^[0-9a-f]{96}$/
const shigurePart = /^[ぁ-んァ-ヶ一-龯a-z]+$/u
type Entry = { character: string, costume: string, variants: string[], source: string, size: number, cutoffY?: number }
export type Timelines = { main: string, waiting: string }
export type Idle = { model: string, eyeX: number, eyeY: number, scale: number }
export type OverrideEntry = {
  file: string
  sha384: string
  mode: 'texture_only'
  variant: string | null
  source: string
}
export type CastMetrics = {
  canvas: { width: number, height: number }
  lenses: Record<string, { anchorY: number }>
  actors: { id: string, pairFrame?: { anchorY: number }, nearFrame?: { anchorY: number } }[]
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function file(path: string, limit: number) {
  const meta = lstatSync(path)
  if (!meta.isFile() || meta.size > limit || !meta.size) throw Error('文件无效 ' + path)
  const data = readFileSync(path)
  if (data.length !== meta.size || data.length > limit) throw Error('文件无效 ' + path)
  return data
}

// Check the bytes that will actually be installed, before moving the old library.
export function writeLibraryFile(path: string, kind: keyof typeof fileLimits, data: string | Buffer) {
  const bytes = Buffer.byteLength(data)
  if (!bytes || bytes > fileLimits[kind]) throw Error('本地待机文件大小无效 ' + path)
  writeFileSync(path, data, { flag: 'wx' })
}

function checkPsb(bytes: Buffer) {
  if (bytes.length < 40 || bytes.length > maxModel || ![3, 4].includes(bytes.readUInt32LE(4)) ||
    bytes.toString('latin1', 0, 4) !== 'PSB\0') throw Error('不是支持的 Pure PSB')
  return bytes
}

export function validateOverrideManifest(
  value: unknown,
  expectedPack: string,
  knownModels: ReadonlySet<string>,
): Record<string, OverrideEntry> {
  if (!isPlainObject(value) || Object.keys(value).length !== 3 ||
    value.version !== 1 || value.pack !== expectedPack || !isPlainObject(value.models)) {
    throw Error('自定义美术覆盖清单无效')
  }
  const entries = Object.entries(value.models)
  if (entries.length === 0) throw Error('自定义美术覆盖清单缺少型号条目')
  const overrides: Record<string, OverrideEntry> = {}
  for (const [rawId, rawEntry] of entries) {
    const id = safeId(rawId)
    if (!knownModels.has(id)) throw Error('自定义美术覆盖型号不存在 ' + id)
    if (!isPlainObject(rawEntry) || Object.keys(rawEntry).length !== 5 ||
      !Object.hasOwn(rawEntry, 'file') || !Object.hasOwn(rawEntry, 'sha384') ||
      !Object.hasOwn(rawEntry, 'mode') || !Object.hasOwn(rawEntry, 'variant') ||
      !Object.hasOwn(rawEntry, 'source')) {
      throw Error('自定义美术覆盖条目无效 ' + id)
    }
    const { file: fileName, sha384, mode, variant, source } = rawEntry
    if (typeof fileName !== 'string' || !safeOverrideFile.test(fileName) || fileName.includes('..')) {
      throw Error('自定义美术覆盖文件名无效 ' + id)
    }
    if (typeof sha384 !== 'string' || !sha384Hex.test(sha384)) {
      throw Error('自定义美术覆盖摘要无效 ' + id)
    }
    if (mode !== 'texture_only') {
      throw Error('自定义美术覆盖模式无效 ' + id)
    }
    const checkedVariant = variant === null ? null : typeof variant === 'string' ? safeId(variant) : undefined
    if (checkedVariant === undefined) throw Error('自定义美术覆盖变体标识无效 ' + id)
    if (typeof source !== 'string' || !source || source.trim() !== source ||
      Array.from(source).length > 200 || /[\p{Cc}\p{Cs}]/u.test(source)) {
      throw Error('自定义美术覆盖来源说明无效 ' + id)
    }
    overrides[id] = { file: fileName, sha384, mode, variant: checkedVariant, source }
  }
  return overrides
}

export function checkTextureOnlyOverride(id: string, overridePsb: Buffer, upstreamPsb: Buffer) {
  let customHeader: ReturnType<typeof readPsb>['header']
  let baseHeader: ReturnType<typeof readPsb>['header']
  try {
    customHeader = readPsb(overridePsb).header
    baseHeader = readPsb(upstreamPsb).header
  } catch (error) {
    throw Error(`自定义美术覆盖 ${id} PSB 校验失败 ${error instanceof Error ? error.message : error}`, { cause: error })
  }
  if (overridePsb.length !== upstreamPsb.length ||
    customHeader.data !== baseHeader.data ||
    !overridePsb.subarray(0, customHeader.data).equals(upstreamPsb.subarray(0, baseHeader.data))) {
    throw Error(`自定义美术覆盖 ${id} 与上游型号结构不符`)
  }
  if (overridePsb.equals(upstreamPsb)) {
    throw Error(`自定义美术覆盖 ${id} 与上游型号完全相同`)
  }
}

function readOverridePsb(dir: string, id: string, entry: OverrideEntry) {
  const path = join(dir, entry.file)
  const raw = file(path, entry.file.endsWith('.gz') ? fileLimits.model : maxModel)
  if (integrity(raw) !== entry.sha384) throw Error(`自定义美术覆盖 ${id} 完整性校验失败 ${path}`)
  const psb = entry.file.endsWith('.gz') ? gunzipSync(raw, { maxOutputLength: maxModel }) : raw
  return checkPsb(psb)
}

// WebShow uses exactly one deflated file with known name and sizes. Never
// unpack to a path supplied by a ZIP, or allocate based on an unbounded size.
export function readModelZip(bytes: Buffer, id: string) {
  const end = bytes.length - 22
  const bad = () => { throw Error('模型 ZIP 无效 ' + id) }
  if (end < 76 || bytes.readUInt32LE(end) !== 0x06054b50 || bytes.readUInt16LE(end + 20) ||
    bytes.readUInt32LE(end + 4) || bytes.readUInt32LE(end + 8) !== 0x10001) bad()
  const c = bytes.readUInt32LE(end + 16)
  if (c < 30 || c + 46 > end || bytes.readUInt32LE(end + 12) !== end - c ||
    bytes.readUInt32LE(c) !== 0x02014b50 || bytes.readUInt32LE(c + 42) ||
    bytes.readUInt32LE(0) !== 0x04034b50 || ![0, 2].includes(bytes.readUInt16LE(6)) ||
    bytes.readUInt16LE(8) !== 8 || !bytes.subarray(4, 28).equals(bytes.subarray(c + 6, c + 30))) bad()
  const packed = bytes.readUInt32LE(18), length = bytes.readUInt32LE(22)
  const size = bytes.readUInt16LE(26), start = 30 + size + bytes.readUInt16LE(28)
  if (start + packed !== c || length > maxModel || length < 40 ||
    c + 46 + size + bytes.readUInt16LE(c + 30) + bytes.readUInt16LE(c + 32) !== end ||
    bytes.toString('utf8', 30, 30 + size) !== id + '.pure.psb' ||
    !bytes.subarray(30, 30 + size).equals(bytes.subarray(c + 46, c + 46 + size))) bad()
  const model = inflateRawSync(bytes.subarray(start, c), { maxOutputLength: length })
  if (model.length !== length || crc32(model) !== bytes.readUInt32LE(14)) bad()
  return checkPsb(model)
}

export function safeId(s: string) {
  if (!/^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/.test(s) || s.length > 100) throw Error('型号名无效 ' + s)
  return s
}

function validateTimelineName(value: unknown, field: string): string {
  if (!isTimelineName(value)) throw Error('待机时间轴名称无效: ' + field)
  return value
}

export function validateTimelines(value: unknown): Timelines {
  if (!isPlainObject(value) || Object.keys(value).length !== 2 ||
    !Object.hasOwn(value, 'main') || !Object.hasOwn(value, 'waiting')) {
    throw Error('待机时间轴配置无效')
  }
  return {
    main: validateTimelineName(value.main, 'main'),
    waiting: validateTimelineName(value.waiting, 'waiting'),
  }
}

function maxAnchorY(cast: CastMetrics): number {
  let max = 0
  for (const lens of Object.values(cast.lenses)) {
    if (!Number.isInteger(lens.anchorY) || lens.anchorY < 0) throw Error('立绘清单镜头锚点无效')
    if (lens.anchorY > max) max = lens.anchorY
  }
  for (const actor of cast.actors) {
    for (const frame of [actor.pairFrame, actor.nearFrame]) {
      if (frame === undefined) continue
      if (!Number.isInteger(frame.anchorY) || frame.anchorY < 0) throw Error('立绘清单角色锚点无效')
      if (frame.anchorY > max) max = frame.anchorY
    }
  }
  return max
}

export function validateBottom(bottom: unknown, cast: CastMetrics): number {
  const height = cast.canvas.height
  if (!Number.isInteger(height) || height <= 0) throw Error('立绘清单画布高度无效')
  const anchor = maxAnchorY(cast)
  if (typeof bottom !== 'number' || !Number.isInteger(bottom) ||
    bottom <= anchor || bottom > height || bottom * 100 <= height * 7) {
    throw Error('待机画布下界无效')
  }
  return bottom
}

export function validateIdleFrame(
  actorId: string,
  idle: unknown,
  reviewedModel: string,
  canvas: { width: number, height: number },
): Idle {
  safeId(actorId)
  if (!Number.isFinite(canvas.width) || canvas.width <= 0 ||
    !Number.isFinite(canvas.height) || canvas.height <= 0) {
    throw Error('立绘清单画布尺寸无效')
  }
  if (!isPlainObject(idle) || Object.keys(idle).length !== 4 ||
    !Object.hasOwn(idle, 'model') || !Object.hasOwn(idle, 'eyeX') ||
    !Object.hasOwn(idle, 'eyeY') || !Object.hasOwn(idle, 'scale') ||
    typeof idle.model !== 'string' || typeof idle.eyeX !== 'number' ||
    typeof idle.eyeY !== 'number' || typeof idle.scale !== 'number') {
    throw Error('待机映射无效 ' + actorId)
  }
  const model = safeId(idle.model)
  if (!model.startsWith(actorId + '-') || model !== reviewedModel) {
    throw Error(`待机映射无效 ${actorId}，需要型号 ${reviewedModel}，实际 ${model}`)
  }
  if (!Number.isFinite(idle.eyeX) || idle.eyeX <= 0 || idle.eyeX > canvas.width ||
    !Number.isFinite(idle.eyeY) || idle.eyeY <= 0 || idle.eyeY > canvas.height ||
    !Number.isFinite(idle.scale) || idle.scale < 0.01 || idle.scale > 20) {
    throw Error('待机映射无效 ' + actorId)
  }
  return { model, eyeX: idle.eyeX, eyeY: idle.eyeY, scale: idle.scale }
}

function formatFloat(value: number) {
  const text = String(value)
  return Number.isInteger(value) && !text.includes('e') && !text.includes('E') ? text + '.0' : text
}

function escapeHeaderJson(raw: string) {
  return raw.replace(/[^\x20-\x7e]/g, ch => '\\u' + ch.charCodeAt(0).toString(16).padStart(4, '0'))
}

// Match Rust's ASCII-escaped x-nekos-idle-frame header encoding and size budget
// so oversized expression track maps fail at import time rather than host startup.
export function validateIdleFrameHeader(
  actorId: string,
  frame: Pick<Idle, 'eyeX' | 'eyeY' | 'scale'>,
  timelines: Timelines & {lift: Lift},
  expressions: Record<string, string>,
  eyes: Record<string, number>,
): string {
  const sortedExpressions = Object.fromEntries(
    Object.keys(expressions).sort().map(key => [key, expressions[key]] as const),
  )
  const sortedEyes = Object.fromEntries(
    Object.keys(eyes).sort().map(key => [key, eyes[key]] as const),
  )
  const raw =
    `{"eyeX":${formatFloat(frame.eyeX)},"eyeY":${formatFloat(frame.eyeY)},"scale":${formatFloat(frame.scale)},` +
    `"timelines":${JSON.stringify(timelines)},` +
    `"expressions":${JSON.stringify(sortedExpressions)},` +
    `"eyes":${JSON.stringify(sortedEyes)}}`
  const header = escapeHeaderJson(raw)
  const bytes = Buffer.byteLength(header, 'utf8')
  if (bytes > MAX_FRAME_HEADER_BYTES) {
    throw Error(`角色 ${actorId} 定位响应头超出大小上限（${bytes} > ${MAX_FRAME_HEADER_BYTES} 字节）`)
  }
  return header
}

export function validateEmoteSettings(
  rawSettings: unknown,
  rawCast: unknown,
  catalogModels: ReadonlySet<string>,
) {
  const settingKeys = ['bottom', 'waiting', 'idle', 'ears', 'shigure'] as const
  if (!isPlainObject(rawSettings) || Object.keys(rawSettings).length !== settingKeys.length ||
    !settingKeys.every(key => Object.hasOwn(rawSettings, key)) ||
    !isPlainObject(rawSettings.idle) || !isPlainObject(rawSettings.ears) || !isPlainObject(rawSettings.shigure)) {
    throw Error('待机配置无效')
  }
  const { portraits: cast, binding } = readPortraitManifest(rawCast)
  if (!binding) throw Error('立绘清单仅支持静态立绘')
  const { tracks, models: reviewed, eyes, lifts } = binding
  const bottom = validateBottom(rawSettings.bottom, cast)
  const timelines = validateTimelines({ main: tracks[cast.expressions.neutral], waiting: rawSettings.waiting })
  const expressions = Object.values(tracks)
  if (expressions.includes(timelines.waiting)) throw Error('等待差分与表情主轨重复')
  const castIds = new Set(cast.actors.map(a => a.id))
  const idleIds = Object.keys(rawSettings.idle)
  if (castIds.size === 0 || castIds.size !== cast.actors.length ||
    idleIds.length !== castIds.size || !idleIds.every(id => castIds.has(id))) {
    throw Error('待机映射角色集合与立绘清单不符')
  }
  const idle: Record<string, Idle> = {}
  for (const id of castIds) {
    idle[id] = validateIdleFrame(id, rawSettings.idle[id], reviewed[id], cast.canvas)
    const lift = lifts.get(id)!
    if (!isCurveLift(lift) && lift.timeline === timelines.waiting) throw Error('等待差分与微跳主轨重复')
    validateIdleFrameHeader(id, idle[id], {...timelines, lift}, tracks, Object.hasOwn(eyes, id) ? eyes[id] : {})
  }
  const shigure: [string, string][] = []
  for (const [rawId, part] of Object.entries(rawSettings.shigure)) {
    const id = safeId(rawId)
    if (typeof part !== 'string' || !shigurePart.test(part)) throw Error('时雨源文件名无效')
    shigure.push([id, part])
  }
  if (shigure.length === 0) throw Error('型号清单数量不符')
  const idleModels = new Set(Object.values(idle).map(frame => frame.model))
  const ears: Record<string, EarRule> = validateEarRules(rawSettings.ears, idleModels, catalogModels, safeId)
  return { cast, castIds, bottom, timelines, expressions, idle, ears, shigure }
}

export function install({ root, web, extra, overrides = null, compiler, dest }: {
  root: string, web: string, extra: string, overrides?: string | null, compiler: string, dest: string
}) {
  const content = join(root, 'content', pack)
  const read = (path: string): unknown => JSON.parse(file(path, fileLimits.manifest).toString('utf8').replace(/^\uFEFF/, ''))
  const rawSettings = read(join(content, 'authoring/emote.json'))
  const rawCast = read(join(content, 'assets/characters/v1/manifest.json'))
  const rawCatalog = read(join(web, 'config/model-catalog.json'))
  const rawPresentation = read(join(web, 'config/model-presentation.json'))
  if (!isPlainObject(rawCatalog) || !isPlainObject(rawPresentation)) throw Error('上游目录配置无效')
  const catalogEntries = Object.entries(rawCatalog)
  if (catalogEntries.length === 0) throw Error('型号清单数量不符')
  const catalogIds = new Set(Object.keys(rawCatalog))
  const { cast, castIds, bottom, timelines, expressions, idle, ears, shigure } =
    validateEmoteSettings(rawSettings, rawCast, catalogIds)
  const knownModels = new Set([...catalogIds, ...shigure.map(([id]) => 'shigure-' + id)])
  const overridePayloads = new Map<string, { entry: OverrideEntry, psb: Buffer }>()
  if (overrides !== null) {
    if (!overrides.trim()) throw Error('自定义美术覆盖目录无效')
    const meta = lstatSync(overrides)
    if (!meta.isDirectory()) throw Error('自定义美术覆盖目录无效 ' + overrides)
    const rawOverrides = read(join(overrides, 'manifest.json'))
    const validated = validateOverrideManifest(rawOverrides, pack, knownModels)
    for (const [id, entry] of Object.entries(validated)) {
      overridePayloads.set(id, { entry, psb: readOverridePsb(overrides, id, entry) })
    }
  }
  const donorBytes = new Map<string, Buffer>()
  const earDonors = new Map<string, EarDonor>()
  for (const [id, rule] of Object.entries(ears)) {
    if (rule.kind !== 'donors') continue
    const sources = rule.donors.map(donorId => {
      let bytes = donorBytes.get(donorId)
      if (!bytes) {
        const zip = file(join(web, 'data', safeId(donorId) + '.pure.psb.zip'), fileLimits.model)
        bytes = readModelZip(zip, donorId)
        donorBytes.set(donorId, bytes)
      }
      return { id: donorId, bytes }
    })
    earDonors.set(id, readEarDonors(sources, rule.times))
  }

  const models: Record<string, Entry> = {}
  const driver = prepareDriver(file(join(web, 'driver/FreeMoteDriver.js'), fileLimits.driver).toString('utf8'))
  mkdirSync(join(root, 'worklog'), { recursive: true })
  const stage = mkdtempSync(join(root, 'worklog', 'emote-install-'))
  let tmp: string | undefined
  try {
    const put = (id: string, character: string, costume: string, variants: string[], source: string, psb: Buffer, cutoffY?: number) => {
      if (Object.hasOwn(models, id) || !id.startsWith(safeId(character) + '-') ||
        typeof costume !== 'string' || !Array.isArray(variants) || !variants.every(v => typeof v === 'string') ||
        (cutoffY !== undefined && !Number.isFinite(cutoffY))) throw Error('型号冲突或元数据无效 ' + id)
      const custom = overridePayloads.get(id)
      let runtime = psb
      let finalVariants = variants
      let finalSource = source
      if (custom) {
        checkTextureOnlyOverride(id, custom.psb, psb)
        runtime = custom.psb
        if (custom.entry.variant && !variants.includes(custom.entry.variant)) {
          finalVariants = [...variants, custom.entry.variant]
        }
        finalSource = custom.entry.source
        console.log(`${id} 使用自定义美术覆盖 ${custom.entry.file}`)
      }
      if (Object.hasOwn(idle, character) && idle[character].model === id) {
        if (Object.hasOwn(ears, id)) {
          const earPlan = planEars(id, runtime, ears[id], earDonors.get(id))
          const aligned = checkPsb(earPlan.build())
          earPlan.verify(aligned)
          console.log(`${id} 耳形连接点对齐 ${earPlan.changes} 处，${runtime.length} → ${aligned.length} 字节`)
          runtime = aligned
        }
        const plan = planExpressions(id, runtime, expressions, timelines.waiting)
        const retimed = checkPsb(plan.build())
        plan.verify(retimed)
        console.log(`${id} 表情主轨 ${expressions.length} 条，缩短 ${plan.changes} 处，${runtime.length} → ${retimed.length} 字节`)
        runtime = retimed
      }
      const folder = join(stage, 'characters', character)
      mkdirSync(folder, { recursive: true })
      const gz = gzipSync(runtime, { level: 5 })
      writeLibraryFile(join(folder, safeId(id) + '.psb.gz'), 'model', gz)
      models[id] = { character, costume, variants: finalVariants, source: finalSource, size: runtime.length, cutoffY }
    }
    for (const [id, v] of catalogEntries) {
      if (!isPlainObject(v) || typeof v.character !== 'string' || typeof v.costume !== 'string' ||
        !Array.isArray(v.variants) || !v.variants.every(item => typeof item === 'string')) {
        throw Error('目录项无效 ' + id)
      }
      const pres = Object.hasOwn(rawPresentation, id) ? rawPresentation[id] : undefined
      if (pres !== undefined && !isPlainObject(pres)) throw Error('展示项无效 ' + id)
      const cutoffY = pres?.cutoffY
      if (cutoffY !== undefined && (typeof cutoffY !== 'number' || !Number.isFinite(cutoffY))) {
        throw Error('展示项无效 ' + id)
      }
      const original = donorBytes.get(id) ??
        readModelZip(file(join(web, 'data', safeId(id) + '.pure.psb.zip'), fileLimits.model), id)
      put(id, v.character, v.costume, v.variants, 'NekoWebShow', original, cutoffY)
    }
    tmp = mkdtempSync(join(tmpdir(), 'nekos-emote-'))
    for (const [id, part] of shigure) {
      const psb = file(join(extra, 'e-mote時雨' + part + '.psb'), maxModel)
      writeFileSync(join(tmp, id + '.psb'), psb, { flag: 'wx' })
    }
    execFileSync(resolve(compiler), ['port', '-p', 'ems', ...shigure.map(([id]) => id + '.psb')], { cwd: tmp, windowsHide: true, timeout: 180000 })
    for (const [id] of shigure) {
      const [costume, ...variants] = id.split('-')
      put('shigure-' + id, 'shigure', costume, variants, 'Extra', checkPsb(file(join(tmp, id + '.ems.psb'), maxModel)))
    }
    if (Object.keys(models).length !== catalogEntries.length + shigure.length) throw Error('型号清单数量不符')
    for (const id of castIds) {
      const model = idle[id].model
      if (models[model]?.character !== id) throw Error('缺少已核对的待机型号 ' + model)
    }
    mkdirSync(join(stage, 'driver'))
    mkdirSync(join(stage, 'notices'))
    writeLibraryFile(join(stage, 'driver', 'FreeMoteDriver.js'), 'driver', driver)
    writeFileSync(join(stage, 'notices', 'NekoWebShow-LICENSE'), file(join(web, 'LICENSE'), 2 * 1024 * 1024), { flag: 'wx' })
    writeFileSync(join(stage, 'notices', 'NekoWebShow.md'), file(join(web, 'readme.md'), 2 * 1024 * 1024), { flag: 'wx' })
    writeFileSync(join(stage, 'notices', 'sources.txt'), [
      'Local models only. Original NEKOPARA artwork © NEKO WORKs and the respective rights holders.',
      'Web model input and catalog: https://github.com/Chocola-X/NekoWebShow',
      'Shigure: user-provided Extra PSBs converted locally with FreeMote PsBuild.',
      'Reviewed idle models receive local ear-junction alignment and expression timeline retiming on import.',
      ...Array.from(overridePayloads.entries(), ([id, { entry }]) => `Local override (${id}): ${entry.source}`),
      'FreeMote SDK v3.9 © Ulysses, Project AZUSA (2018). Local adaptation for CSP, isolated heap.',
      'https://github.com/Project-AZUSA/FreeMote-SDK | https://creativecommons.org/licenses/by-nc-sa/4.0/'
    ].join('\n'), { flag: 'wx' })
    writeLibraryFile(join(stage, 'manifest.json'), 'manifest',
      JSON.stringify({ version: 1, pack, bottom, timelines, idle, models }, null, 2) + '\n')
    mkdirSync(dirname(dest), { recursive: true })
    const existing = lstatSync(dest, { throwIfNoEntry: false })
    if (existing) {
      if (!existing.isDirectory()) throw Error('资源库目录无效')
      const prev = read(join(dest, 'manifest.json'))
      if (!isPlainObject(prev) || prev.pack !== pack || prev.version !== 1) throw Error('拒绝覆盖未知目录')
      const backupDir = mkdtempSync(join(root, 'worklog', 'emote-previous-'))
      const backup = join(backupDir, pack)
      try {
        renameSync(dest, backup)
      } catch (e) {
        rmSync(backupDir, { recursive: true, force: true })
        throw e
      }
      try {
        renameSync(stage, dest)
      } catch (e) {
        try {
          renameSync(backup, dest)
          rmSync(backupDir, { recursive: true, force: true })
        } catch (restoreError) {
          console.error('恢复原库失败', backup, restoreError)
          throw new Error('替换资源库失败且无法恢复原库，备份保留在 ' + backup, { cause: e })
        }
        throw e
      }
      console.log('原库已保留在', backup)
    } else renameSync(stage, dest)
    console.log(dest, Object.keys(models).length, '个型号，', cast.actors.length, '个待机型号。驱动完整性', integrity(driver))
  } finally {
    if (tmp) rmSync(tmp, { recursive: true, force: true })
    rmSync(stage, { recursive: true, force: true })
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const { values } = parseArgs({
    options: {
      web: { type: 'string' },
      extra: { type: 'string' },
      overrides: { type: 'string' },
      out: { type: 'string' },
      psbuild: { type: 'string' },
      help: { type: 'boolean' },
    },
  })
  if (values.help) console.log([
    'npm run emote:import -- --psbuild PATH [--web NekoWebShow] [--extra vol_extra_emote] [--overrides DIR] [--out PATH]',
    '默认仅使用上游导入源；如需套用本地自定义美术修订，请通过 --overrides 指定含 manifest.json 的目录。',
  ].join('\n'))
  else {
    if (!values.psbuild) throw Error('请通过 --psbuild 指定本机 FreeMote PsBuild 的路径')
    if (values.overrides !== undefined && !values.overrides.trim()) {
      throw Error('自定义美术覆盖目录无效')
    }
    install({
      root,
      web: values.web ?? defaultWeb,
      extra: values.extra ?? defaultExtra,
      overrides: values.overrides ? resolve(values.overrides) : null,
      compiler: values.psbuild,
      dest: values.out ? resolve(values.out) : defaultDest,
    })
  }
}
