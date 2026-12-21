import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import { sameFile, writeJsonAtomic } from '../shared/files.ts'
import { renderPromptTemplate } from '../config.ts'
import { standardPath, makeBatch } from '../agent/studio.ts'
import type { AgentContext } from '../agent/tasks.ts'
import {
  isPlainObject,
  requireNonEmptyString as text,
  requirePositiveInt,
  resolveSafeRelativePath,
} from '../contracts/manifest-boundary.ts'
import type { Defect } from '../contracts/manifest.ts'
import { decodePng } from '../image/png.ts'
import { project } from '../image/matte.ts'
import { pixelsEqual } from '../image/pixels.ts'
import { paint } from './painting.ts'
import { cuts } from './adv.ts'
import { parallel } from '../shared/scheduler.ts'
import type { Cell } from '../contracts/spec.ts'
import { ask } from '../agent/ask.ts'
import { designProof } from './proof.ts'
import { authorizedCamera, cellAssignment, readDesignChoices } from './choices.ts'
import type { Camera, DesignBrief, DesignChoice, DesignRound } from './types.ts'

type Candidate = { png: string; camera: Camera; master?: string }

function strings(value: unknown, field: string) {
  if (!Array.isArray(value)) throw new Error('缺少设计依据 ' + field)
  return value.map((v) => text(v, field))
}

function plans(response: Record<string, unknown>, count: number, cameras: Camera[]) {
  if (!Array.isArray(response.plans) || response.plans.length !== count) throw new Error('构图计划数量不符')
  const seen = new Set<string>()
  return response.plans.map((item: unknown) => {
    if (!isPlainObject(item) || !isPlainObject(item.staging)) throw new Error('缺少动作设计')
    const direction = text(item.direction, 'direction')
    if (seen.has(direction)) throw new Error('重复构图计划')
    seen.add(direction)
    const { staging } = item
    return {
      direction,
      camera: authorizedCamera(item.camera, cameras),
      staging: {
        balance: text(staging.balance, 'balance'),
        actorLeft: text(staging.actorLeft, 'actorLeft'),
        actorRight: text(staging.actorRight, 'actorRight'),
        contact: text(staging.contact, 'contact'),
        readability: text(staging.readability, 'readability'),
      },
    }
  })
}

function perception(raw: Record<string, unknown>) {
  if (raw.completed !== true) throw new Error('动作盲读未完成')
  return {
    action: text(raw.action, 'action'),
    staging: text(raw.staging, 'staging'),
    mobile: text(raw.mobile, 'mobile'),
  }
}

function assessment(result: Record<string, unknown>, cell: string) {
  if (result.completed !== true || !Array.isArray(result.defects)) throw new Error('宏观验收未完成')
  const preserve = strings(result.preserve, 'preserve')
  const summary = text(result.summary, 'summary')
  const defects = result.defects.map((issue: unknown, i): Defect => {
    if (!isPlainObject(issue)) throw new Error('缺少宏观问题举证')
    const key = 'macro_' + cell + '_' + i
    return {
      id: key,
      rootCauseId: key,
      title: text(issue.title, 'title'),
      domain: '构图与表演',
      trigger: cell,
      acceptance: text(issue.acceptance, 'acceptance'),
      reproduced: true,
      source: 'macro_pick',
      evidence: [
        { kind: 'note', text: text(issue.trigger, 'trigger') },
        ...designProof(issue).map((note) => ({ kind: 'note' as const, text: note })),
      ],
    }
  })
  if (!defects.length && !preserve.length) throw new Error('缺少已成立的设计依据')
  return { summary, preserve, defects }
}

function briefFor({ spec, behaviors }: DesignBrief, cell: Cell) {
  const { requests, cameras, supplied } = cellAssignment(cell, behaviors)
  return {
    cameras,
    supplied,
    request: {
      name: spec.name,
      identity: spec.identity,
      accessories: spec.accessories,
      expressions: spec.expressions,
      pose: cell.pose,
      outfit: cell.outfit,
      cell: cell.id,
      behaviors: requests,
      canvas: spec.canvas,
      background: spec.background,
    },
  }
}

function preflight(file: string, brief: DesignBrief) {
  if (!fs.lstatSync(file).isFile()) throw new Error('候选原稿必须是普通文件')
  return project(brief.spec, decodePng(fs.readFileSync(file))).image
}

function copy(file: string, target: string) {
  fs.mkdirSync(path.dirname(target), { recursive: true })
  if (!fs.existsSync(target)) fs.copyFileSync(file, target, fs.constants.COPYFILE_EXCL)
  if (!sameFile(file, target)) throw new Error('初始候选发生变化')
}

// Build every candidate set. A shared cell may be identical in several
// alternatives. Only a duplicate of the complete set is redundant.
export async function createDesigns(ctx: AgentContext, dir: string, brief: DesignBrief): Promise<string[]> {
  const { spec, reference } = brief
  const count = requirePositiveInt(brief.candidateCount, '候选数')
  const standard = fs.readFileSync(standardPath, 'utf8')
  const tasks = spec.cells.map((cell, i) => {
    const data = briefFor(brief, cell)
    if (data.supplied.length > count) throw new Error('已有设计稿数量超出委托')
    for (const c of data.supplied) preflight(c.png, brief)
    return { cell, i, ...data }
  })
  const roots = Array.from({ length: count }, (_, i) => path.join(dir, 'set-' + (i + 1)))
  const choices = roots.map(() => new Array<DesignChoice>(tasks.length))
  const possible = roots.map((_, i) => new Set(Array.from({ length: i }, (_, j) => j)))
  const batch = makeBatch(ctx, spec, '初始构图 ')
  await parallel(tasks, ctx.config.budget.concurrency, async ({ cell, i, supplied, cameras, request }) => {
    ctx.signal?.throwIfAborted()
    const id = cell.id,
      folder = path.join(dir, 'production', id)
    const candidates: Candidate[] = [...supplied]
    const missing = count - candidates.length
    if (missing > 0) {
      const refs = [reference, ...candidates.map((c) => c.png)]
      const targetCuts = Object.fromEntries(cameras.flatMap((k) => (k === 'full' ? [] : [[k, cuts[k]]])))
      const contract = JSON.stringify({ ...request, cameras, targetCuts, margin: spec.margin })
      const reply = await ask(
        ctx,
        'macro_plan',
        path.join(folder, 'plan'),
        { BRIEF: contract, STANDARD: standard, COUNT: String(missing) },
        refs,
        (v) => plans(v, missing, cameras),
      )
      const template = fs.readFileSync(path.join(import.meta.dirname, '../prompts/macro_drawing.txt'), 'utf8')
      for (const [index, plan] of reply.entries()) {
        const task = path.join(folder, 'drawing-' + index)
        const goal = renderPromptTemplate(template, { BRIEF: contract, PLAN: JSON.stringify(plan) })
        await paint(batch, cell, refs, task, { goal })
        candidates.push({
          png: path.join(task, 'source.png'),
          camera: plan.camera,
          master: path.join(task, 'master.xcf'),
        })
      }
    }
    const frames = candidates.map((c) => preflight(c.png, brief))
    for (const [index, candidate] of candidates.entries()) {
      for (const j of possible[index]) {
        if (candidates[j].camera !== candidate.camera || !pixelsEqual(frames[j], frames[index]))
          possible[index].delete(j)
      }
      const dest = roots[index]
      copy(candidate.png, path.join(dest, 'originals', id + '.png'))
      if (candidate.master) copy(candidate.master, path.join(dest, 'authors', id + '.xcf'))
      choices[index][i] = {
        cell: id,
        camera: candidate.camera,
        preserve: [...new Set([cell.pose.brief, cell.outfit.brief, ...request.behaviors.map((b) => b.intent)])],
      }
    }
  })
  if (possible.some((s) => s.size)) throw new Error('初始整套构图和镜头重复')
  for (const [index, root] of roots.entries()) {
    const choiceFile = path.join(root, 'choices.json')
    if (fs.existsSync(choiceFile) && !equal([...readDesignChoices(root, brief).values()], choices[index]))
      throw new Error('初始设计约束已变化')
    writeJsonAtomic(choiceFile, choices[index])
    copy(standardPath, path.join(root, 'standard.md'))
  }
  return roots
}

// Each review concerns one current set. Only its material, the immutable
// commission and the blind reading can enter the informed review.
export async function inspectMacro(input: Pick<DesignRound, 'ctx' | 'brief' | 'dir' | 'out'>) {
  const { ctx, brief, dir, out } = input
  const standard = text(fs.readFileSync(path.join(out, 'standard.md'), 'utf8'), 'standard')
  if (standard !== fs.readFileSync(standardPath, 'utf8').trim()) throw new Error('宏观设计标准变化')
  const decisions = readDesignChoices(out, brief)
  const png = (file: string) =>
    resolveSafeRelativePath(out, file, '设计图', { allowedExtensions: ['.png'] }).absolute
  const tasks = brief.spec.cells.map((cell, i) => {
    const { request } = briefFor(brief, cell)
    const id = cell.id
    const lens = decisions.get(id)!.camera
    const file = png('originals/' + id + '.png')
    preflight(file, brief)
    const shots = (folder: string, count: number) =>
      Array.from({ length: count }, (_, j) => {
        const screenshot = png(folder + '/' + id + '/' + j + '.png')
        decodePng(fs.readFileSync(screenshot))
        return screenshot
      })
    return { id, i, lens, request, file, blind: shots('blind', 2), desktop: shots('views', 4)[0] }
  })
  const choices: DesignChoice[] = [],
    defects: Defect[][] = []
  await parallel(tasks, ctx.config.budget.concurrency, async ({ id, i, lens, request, file, blind, desktop }) => {
    ctx.signal?.throwIfAborted()
    const where = path.join(dir, 'macro', id)
    const reading = await ask(ctx, 'macro_read', path.join(where, 'blind'), {}, blind, perception)
    const selected = await ask(
      ctx,
      'macro_pick',
      path.join(where, 'inspect'),
      { BRIEF: JSON.stringify(request), STANDARD: standard, OPTIONS: JSON.stringify({ camera: lens, reading }) },
      [desktop, file],
      (v) => assessment(v, id),
    )
    choices[i] = { cell: id, camera: lens, preserve: selected.preserve }
    defects[i] = selected.defects
  })
  return { choices, defects: defects.flat() }
}
