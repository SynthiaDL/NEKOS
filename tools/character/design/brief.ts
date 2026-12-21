import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import {
  isPlainObject,
  validateRect,
  requireNonEmptyString as text,
  requirePositiveInt,
  resolveSafeRelativePath,
} from '../contracts/manifest-boundary.ts'
import { actorSpec } from '../contracts/spec.ts'
import { readJson, writeJsonAtomic, sameFile } from '../shared/files.ts'
import { decodePng } from '../image/png.ts'
import { repairLimit } from '../contracts/manifest.ts'
import { standardPath } from '../agent/studio.ts'
import { cellAssignment } from './choices.ts'
import type { PipelineConfig } from '../config.ts'
import type { DesignBrief, Behavior, Camera } from './types.ts'

function object(v: unknown, fields: string[]) {
  if (!isPlainObject(v) || !equal(Object.keys(v).sort(), fields.sort()))
    throw new Error('设计输入应完整提供 ' + fields.join(','))
  return v
}
function ids(values: unknown, label: string) {
  if (!Array.isArray(values) || !values.length) throw new Error(label + ' 为空')
  const normalized = values.map((x) => text(x, label))
  if (new Set(normalized).size !== normalized.length) throw new Error(label + ' 重复')
  return normalized
}
function camera(v: unknown): Camera {
  if (v !== 'full' && v !== 'thigh' && v !== 'waist') throw new Error('未知镜头')
  return v
}
export type Limits = Record<'design' | 'exploration', number>
export function limits(raw: unknown): Limits {
  const v = object(raw, ['design', 'exploration'])
  return {
    design: repairLimit(v.design, 'design'),
    exploration: repairLimit(v.exploration, 'exploration'),
  }
}
export function loadDesign(file: string) {
  const dir = path.dirname(file)
  const doc = object(readJson(file), [
    'matrix',
    'reference',
    'background',
    'lines',
    'candidateCount',
    'behaviors',
    'repairs',
    'explorations',
    'maxJobs',
  ])
  const png = (rel: unknown) => {
    const p = resolveSafeRelativePath(dir, rel, '设计图', { allowedExtensions: ['.png'] }).absolute
    decodePng(fs.readFileSync(p))
    return p
  }
  const raw =
    typeof doc.matrix === 'string'
      ? readJson(resolveSafeRelativePath(dir, doc.matrix, '矩阵', { allowedExtensions: ['.json'] }).absolute)
      : doc.matrix
  const spec = actorSpec(raw)
  const candidateCount = requirePositiveInt(doc.candidateCount, 'candidateCount')

  if (!Array.isArray(doc.lines) || doc.lines.length !== 2 || !Array.isArray(doc.behaviors))
    throw new Error('需要长短对白和行为需求')
  const lines: [string, string] = [text(doc.lines[0], '短对白'), text(doc.lines[1], '长对白')]
  const behaviors: Behavior[] = doc.behaviors.map((item) => {
    const b = object(item, ['id', 'intent', 'usage', 'cells', 'cameras', 'candidates'])
    const cells = ids(b.cells, '行为格')
    if (!cells.every((id) => spec.cells.some((c) => c.id === id))) throw new Error('行为引用了禁用或不存在的格')
    const cameras = ids(b.cameras, '镜头').map(camera)
    if ((b.usage !== 'state' && b.usage !== 'event' && b.usage !== 'transition') || !Array.isArray(b.candidates))
      throw new Error('行为时长或候选无效')
    if (cells.length !== 1 && b.candidates.length) throw new Error('已有设计稿需精确指定一格')
    const candidates = b.candidates.map((v) => {
      const c = object(v, ['png', 'camera'])
      return { png: png(c.png), camera: camera(c.camera) }
    })
    return {
      id: text(b.id, '行为编号'),
      intent: text(b.intent, '行为需求'),
      usage: b.usage,
      cells,
      cameras,
      candidates,
    }
  })
  ids(
    behaviors.map((b) => b.id),
    '行为编号',
  )
  for (const cell of spec.cells) {
    if (cellAssignment(cell, behaviors).supplied.length > candidateCount)
      throw new Error('已有设计稿数量超出委托 ' + cell.id)
  }
  const brief: DesignBrief = {
    spec,
    reference: png(doc.reference),
    background: png(doc.background),
    candidateCount,
    lines,
    behaviors,
  }
  const maxJobs = requirePositiveInt(doc.maxJobs, '最大派工数')
  if (!Array.isArray(doc.explorations)) throw new Error('须明确探索目标列表')
  const explorations = doc.explorations.map((item) => {
    const x = object(item, ['cell', 'goal', 'allowed'])
    const cell = text(x.cell, '探索格')
    if (!spec.cells.some((c) => c.id === cell) || !Array.isArray(x.allowed)) throw new Error('审美探索范围无效')
    return {
      cell,
      goal: text(x.goal, '探索目标'),
      allowed: x.allowed.map((v) =>
        validateRect(object(v, ['left', 'top', 'width', 'height']), spec.canvas, '探索授权范围'),
      ),
    }
  })
  if (explorations.length > 0)
    ids(
      explorations.map((x) => x.cell),
      '探索格',
    )
  const repairs = limits(doc.repairs)
  if (repairs.exploration && !explorations.length) throw new Error('探索额度缺少明确目标')
  return { raw, brief, repairs, explorations, maxJobs }
}

export function designInputs(
  root: string,
  file: string,
  configFile: string,
  plan: ReturnType<typeof loadDesign>,
  config: PipelineConfig,
  create: boolean,
) {
  const dir = path.join(root, 'inputs')
  const pin = (from: string, name: string) => {
    const to = path.join(dir, name)
    if (create) {
      fs.mkdirSync(path.dirname(to), { recursive: true })
      fs.copyFileSync(from, to, fs.constants.COPYFILE_EXCL)
    }
    if (!sameFile(from, to)) throw new Error('设计输入已变化 ' + name)
    return to
  }
  pin(file, 'brief.json')
  pin(configFile, 'config.json')
  pin(standardPath, 'standard.md')
  const schemas = new Set<string>()
  for (const [name, role] of Object.entries(config.roles)) {
    pin(role.promptFile.absolute, 'rules/' + name + '.txt')
    if (!schemas.has(role.schemaFile.relative)) {
      pin(role.schemaFile.absolute, 'contracts/' + role.schemaFile.relative)
      schemas.add(role.schemaFile.relative)
    }
  }
  for (const name of ['design_job', 'macro_drawing', 'design-brief']) {
    pin(path.resolve(import.meta.dirname, '../prompts', name + '.txt'), 'rules/' + name + '.txt')
  }
  const matrix = path.join(dir, 'matrix.json')
  if (create) writeJsonAtomic(matrix, plan.raw)
  if (!equal(readJson(matrix), plan.raw)) throw new Error('设计矩阵发生变化')
  const { brief } = plan
  const frozen: DesignBrief = {
    ...brief,
    reference: pin(brief.reference, 'reference.png'),
    background: pin(brief.background, 'background.png'),
    behaviors: brief.behaviors.map((b, i) => ({
      ...b,
      candidates: b.candidates.map((c, n) => ({ ...c, png: pin(c.png, 'images/' + i + '-' + n + '.png') })),
    })),
  }
  return frozen
}
