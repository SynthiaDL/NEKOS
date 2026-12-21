import { drainQueue } from '../shared/scheduler.ts'
import fs from 'node:fs'
import path from 'node:path'
import { checkPixels, type RgbaImage } from '../image/pixels.ts'
import { writeJsonAtomic } from '../shared/files.ts'
import {
  isPlainObject,
  requireNonEmptyString as text,
  requirePositiveInt as positive,
  validateRect,
  type CanvasSize,
} from '../contracts/manifest-boundary.ts'
import { decodePng } from '../image/png.ts'

export type EditRegion = ReturnType<typeof validateRect>
function regionMask(width: number, height: number, boxes: EditRegion[]) {
  const result = new Uint8Array(width * height)
  for (const { left, top, width: w, height: h } of boxes)
    for (let y = top; y < top + h; y++) result.fill(255, y * width + left, y * width + left + w)
  if (!result.includes(255) || !result.includes(0)) throw new Error('局部返修必须保留未授权区域')
  return result
}

export type Job = {
  cell: string
  roots: string[]
  goal: string
  scope: 'local' | 'whole'
  regions: EditRegion[]
}
export type PlanCell = CanvasSize & { id: string; roots: string[]; allowed: EditRegion[] }
export class UnsafeCandidate extends Error {}

function identifier(v: unknown, label: string) {
  const id = text(v, label)
  if (v !== id) throw new Error('编号不能含首尾空格 ' + label)
  return id
}
function fields(v: unknown, keys: string[]) {
  if (!isPlainObject(v) || Object.keys(v).length !== keys.length || !keys.every((k) => Object.hasOwn(v, k)))
    throw new Error('生产规划字段不符 ' + keys.join(','))
  return v
}

function identifiers(v: unknown, label: string) {
  if (!Array.isArray(v)) throw new Error('缺少编号列表 ' + label)
  const ids = v.map((id) => identifier(id, label))
  if (ids.length !== new Set(ids).size) throw new Error('重复编号 ' + label)
  return ids
}

function rectangles(v: unknown, canvas: CanvasSize) {
  if (!Array.isArray(v)) throw new Error('缺少生产矩形列表')
  return v.map((box) => validateRect(fields(box, ['left', 'top', 'width', 'height']), canvas, '生产区域'))
}

// The cell identifies the complete assignment for this candidate. Reject
// duplicates before considering individual goals, even on disjoint regions.
function assignments(values: readonly unknown[]) {
  const byCell = new Map<string, Record<string, unknown>>()
  for (const value of values) {
    const item = fields(value, ['cell', 'roots', 'goal', 'scope', 'regions'])
    const cell = identifier(item.cell, '格编号')
    if (byCell.has(cell)) throw new Error('重复派工 ' + cell + '，每格仅允许一个 Worker')
    byCell.set(cell, item)
  }
  return byCell
}

function readJob(cell: string, item: Record<string, unknown>, canvas: CanvasSize) {
  const { scope } = item
  const regions = rectangles(item.regions, canvas)
  if (scope !== 'whole' && scope !== 'local') throw new Error('未知生产范围')
  if (scope === 'whole' && regions.length) throw new Error('越权整稿修改 ' + cell)
  if (scope === 'local' && !regions.length) throw new Error('局部任务必须指定区域 ' + cell)
  const job: Job = { cell, goal: text(item.goal, '生产目标'), scope, regions, roots: identifiers(item.roots, '根因') }
  const mask = scope === 'local' ? regionMask(canvas.width, canvas.height, regions) : undefined
  return { job, mask }
}

export function decodePlan(raw: unknown, cells: PlanCell[], maxJobs: number): Job[] | 'declined' {
  positive(maxJobs, 'maxJobs')
  const plan = fields(raw, ['completed', 'jobs'])
  if (!Array.isArray(plan.jobs)) throw new Error('生产规划缺少任务数组')
  if (plan.completed === false && !plan.jobs.length) return 'declined'
  if (plan.completed !== true || !plan.jobs.length) throw new Error('生产规划未完成或没有任务')
  const byCell = assignments(plan.jobs)
  if (byCell.size > maxJobs) throw new Error('生产任务超出预算')
  const pending = new Map(cells.map((c) => [c.id, c]))
  if (!cells.length || pending.size !== cells.length) throw new Error('生产格缺失或重复')
  const jobs: Job[] = []
  for (const [cell, item] of byCell) {
    const spec = pending.get(cell)
    if (!spec) throw new Error('派工引用未知格 ' + cell)
    pending.delete(cell)
    const width = positive(spec.width, '画布宽')
    const height = positive(spec.height, '画布高')
    if (width > 16384 || height > 16384) throw new Error('生产画布超出 PNG 范围')
    const { job, mask } = readJob(cell, item, spec)
    const roots = new Set(identifiers(spec.roots, '委托根因'))
    for (const id of job.roots) if (!roots.delete(id)) throw new Error('未知派工根因 ' + id)
    if (roots.size) throw new Error('遗漏生产根因 ' + [...roots].join(','))
    const authorized = rectangles(spec.allowed, spec)
    if (authorized.length) {
      if (!mask) throw new Error('越权整稿修改 ' + cell)
      const permit = regionMask(width, height, authorized)
      if (mask.some((v, i) => v && !permit[i])) throw new Error('超出生产授权区域 ' + cell)
    }
    jobs.push(job)
  }
  if (pending.size) throw new Error('遗漏生产格 ' + [...pending.keys()].join(','))
  return jobs
}

function bytes(file: string) {
  if (!fs.lstatSync(file).isFile()) throw new Error('画稿不是普通文件')
  return fs.readFileSync(file)
}

function checkedDelta(input: RgbaImage, candidate: RgbaImage, cell: string, mask: Uint8Array | undefined) {
  const { width, height } = input
  if (candidate.width !== width || candidate.height !== height)
    throw new UnsafeCandidate('候选画布尺寸变化 ' + cell)
  const allowed = mask ?? new Uint8Array(width * height).fill(255)
  try {
    return checkPixels(cell, input, candidate, allowed)
  } catch (error) {
    throw new UnsafeCandidate('候选越过保护区 ' + cell, { cause: error })
  }
}

export async function runJobs(
  jobs: Job[],
  sources: ReadonlyMap<string, string>,
  dir: string,
  concurrency: number,
  worker: (j: Job, input: string) => Promise<string>,
  signal?: AbortSignal,
): Promise<Map<string, string>> {
  signal?.throwIfAborted()
  positive(concurrency, 'concurrency')
  // Check the whole dispatch against the actual sources before any paid work.
  const byCell = assignments(jobs)
  if (!byCell.size || byCell.size < sources.size) throw new Error('遗漏生产格')
  const inputs = [...byCell].map(([cell, item]) => {
    const file = sources.get(cell)
    if (!file) throw new Error('缺少本格原稿 ' + cell)
    const data = bytes(file)
    const image = decodePng(data)
    if (image.bitDepth !== 8) throw new Error('工作副本须为 8 位 PNG ' + cell)
    return { ...readJob(cell, item, image), file, data }
  })

  fs.mkdirSync(dir, { recursive: true })
  const work = fs.mkdtempSync(path.join(dir, 'revision-'))
  const results: { selected: string; data: Buffer }[] = []
  const errors = await drainQueue(inputs, concurrency, async ({ job, mask, data }, index) => {
    const folder = path.join(work, 'job-' + index)
    fs.mkdirSync(folder)
    const input = path.join(folder, 'input.png')
    fs.writeFileSync(input, data, { flag: 'wx' })
    signal?.throwIfAborted()
    const candidate = await worker(structuredClone(job), input)
    signal?.throwIfAborted()
    if (!bytes(input).equals(data)) throw new Error('Worker 输入副本发生变化 ' + job.cell)
    const submitted = bytes(candidate)
    const output = decodePng(submitted)
    if (output.bitDepth !== 8) throw new UnsafeCandidate('候选不是 8 位 PNG ' + job.cell)
    const changed = checkedDelta(decodePng(data), output, job.cell, mask)
    const snapshot = path.join(folder, 'output.png')
    if (path.resolve(candidate) !== path.resolve(snapshot)) fs.writeFileSync(snapshot, submitted, { flag: 'wx' })
    writeJsonAtomic(path.join(folder, 'job.json'), { job, changed })
    // Keep the exact encoding paired with the selected painting's XCF.
    results[index] = changed ? { selected: snapshot, data: submitted } : { selected: input, data }
  }, signal)
  for (const { file, data } of inputs)
    if (!bytes(file).equals(data)) throw new Error('制作期间原稿发生变化')
  if (errors.length) throw errors.find((e) => !(e instanceof UnsafeCandidate)) ?? errors[0]
  return new Map(inputs.map(({ job }, i) => {
    const { selected, data } = results[i]
    if (!bytes(selected).equals(data)) throw new Error('已核验稿件发生变化 ' + job.cell)
    return [job.cell, selected]
  }))
}
