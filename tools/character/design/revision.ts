import fs from 'node:fs'
import path from 'node:path'
import { writeJsonAtomic, sameFile } from '../shared/files.ts'
import { renderPromptTemplate } from '../config.ts'
import { decodePng } from '../image/png.ts'
import { MatteError, project } from '../image/matte.ts'
import { paint } from './painting.ts'
import type { AgentContext } from '../agent/tasks.ts'
import type { RoleOutput } from '../contracts/output.ts'
import { standardPath, makeBatch } from '../agent/studio.ts'
import { ask, indexOriginals } from '../agent/ask.ts'
import { decodePlan, runJobs, UnsafeCandidate, type PlanCell } from './jobs.ts'
import { requiresScreens, shortViews } from './evidence.ts'
import { rejectedRegressions } from './micro.ts'
import { cellAssignment, readDesignChoices } from './choices.ts'
import type { DesignRound } from './types.ts'
import type { loadDesign } from './brief.ts'

export type Plan = ReturnType<typeof loadDesign>
type Goals = DesignRound['requirements']
function tasks(
  plan: Plan,
  goals: Goals,
  kind: 'repair' | 'explore',
  source: string,
  rejected: string[],
  comparisonOutput: RoleOutput,
) {
  const {
    brief: { spec, behaviors },
  } = plan
  const choices = readDesignChoices(source, plan.brief)
  const covered = new Set<string>()
  const members = spec.cells.flatMap((cell) => {
    const id = cell.id
    const applies = (g: Goals['open'][number]) => g.checks.some((c) => c.trigger === id)
    const open = goals.open.filter(applies).map((g, i) => {
      if (g.checks.some((c) => c.trigger !== id)) throw new Error('设计根因跨格')
      covered.add(g.rootCauseId)
      return { root: 'D' + (i + 1), checks: g.checks }
    })
    const preserve = goals.preserve.filter(applies).map((g) => g.checks)
    const intent = kind === 'explore' ? plan.explorations.find((x) => x.cell === id) : undefined
    const feedback = goals.feedback?.find((x) => x.cell === id)
    if (!feedback && !intent && !open.length) return []
    const regressions = rejectedRegressions(rejected, id, comparisonOutput)
    const image = path.join(source, 'originals', id + '.png')
    const { width, height } = decodePng(fs.readFileSync(image))
    if (intent?.allowed.length && (width !== spec.canvas.width || height !== spec.canvas.height))
      throw new UnsafeCandidate('局部探索授权与源稿原生尺寸不匹配，保留现用稿')
    const authorized: PlanCell = {
      id,
      width,
      height,
      allowed: feedback?.allowed ?? intent?.allowed ?? [],
      roots: open.map((o) => o.root),
    }
    const request = {
      cell: id,
      pose: cell.pose,
      outfit: cell.outfit,
      design: choices.get(id)!,
      behaviors: cellAssignment(cell, behaviors).requests,
    }
    return [
      {
        id,
        cell,
        image,
        screens: requiresScreens(goals, id) ? shortViews(source, id) : [],
        authorized,
        request,
        goals: {
          open, preserve, feedback: feedback?.goal, explore: intent?.goal,
          avoidRegressionsFromRejectedCandidates: regressions.length ? regressions : undefined,
        },
      },
    ]
  })
  if (!members.length || covered.size !== goals.open.length) throw new Error('生产计划缺少目标或未覆盖全部未结项')
  return members
}
export async function produceRevision(
  ctx: AgentContext,
  plan: Plan,
  dir: string,
  staging: string,
  source: string,
  goals: Goals,
  kind: 'repair' | 'explore',
  rejected: string[],
) {
  const { spec, reference } = plan.brief
  const members = tasks(plan, goals, kind, source, rejected, ctx.config.outputs.micro_compare)
  if (members.length > plan.maxJobs) throw new Error('派工上限小于需要修改的格数')
  const cells = members.map((m) => m.authorized)
  const plannerImages = members.map((m) => m.image)
  const subject = {
    name: spec.name,
    identity: spec.identity,
    accessories: spec.accessories,
    expressions: spec.expressions,
  }
  const variables = {
    BRIEF: JSON.stringify({
      ...subject,
      standard: fs.readFileSync(standardPath, 'utf8'),
      cells: members.map((m, i) => ({
        ...m.request,
        attachment: i + 1,
        screens: m.screens.length ? m.screens.map((file) => plannerImages.push(file)) : undefined,
      })),
    }),
    GOALS: JSON.stringify({ kind, items: members.map((m) => ({ cell: m.id, ...m.goals })) }),
    LIMITS: JSON.stringify({ cells, maxJobs: plan.maxJobs }),
  }
  const decode = (r: unknown) => {
    try {
      const result = decodePlan(r, cells, plan.maxJobs)
      if (result === 'declined' && !goals.feedback) throw new Error('生产规划未完成，授权或资源不足')
      return result
    } catch (error) {
      if (goals.feedback && error instanceof Error)
        throw new UnsafeCandidate('未采纳人工返修计划 · ' + error.message, { cause: error })
      throw error
    }
  }
  const jobs = await ask(
    ctx,
    'production_plan',
    path.join(dir, 'planner'),
    variables,
    plannerImages,
    decode,
  )
  // Seal a valid refusal before returning the unchanged parent to human review.
  if (jobs === 'declined') throw new UnsafeCandidate('人工返修的授权或资源不足，无法派工')
  const byCell = new Map(members.map((m) => [m.id, m]))
  const workerDir = (cell: string) => path.join(dir, 'workers', cell)
  const batch = makeBatch(ctx, spec)
  const template = fs.readFileSync(path.resolve(import.meta.dirname, '../prompts/design_job.txt'), 'utf8')
  const paths = await runJobs(
    jobs,
    new Map(members.map((m) => [m.id, m.image])),
    staging,
    ctx.config.budget.concurrency,
    async (job, input) => {
      const m = byCell.get(job.cell)!
      const target = workerDir(m.id)
      const refs = indexOriginals([input, reference, ...m.screens])
      const [base, identity, ...screens] = refs.slots
      const goal = renderPromptTemplate(template, {
        JOB: JSON.stringify(job),
        GOALS: JSON.stringify({
          request: m.request,
          open: m.goals.open,
          protect: m.goals.preserve,
          avoidRegressionsFromRejectedCandidates: m.goals.avoidRegressionsFromRejectedCandidates,
          feedback: m.goals.feedback,
          explore: m.goals.explore,
        }),
      })
      await paint(
        batch,
        m.cell,
        refs.images,
        target,
        { goal, images: { base, identity, screens: screens.length ? screens : undefined } },
        input,
      )
      refs.verify()
      return path.join(target, 'source.png')
    },
    ctx.signal,
  )
  const output = path.join(staging, 'input')
  fs.mkdirSync(path.join(output, 'originals'), { recursive: true })
  for (const filename of ['standard.md', 'choices.json'])
    fs.copyFileSync(path.join(source, filename), path.join(output, filename))
  const changed: string[] = []
  for (const { id } of spec.cells) {
    const f = 'originals/' + id + '.png',
      before = path.join(source, f)
    const selected = paths.get(id) ?? before
    const altered = !sameFile(before, selected)
    if (altered) changed.push(id)
    fs.copyFileSync(selected, path.join(output, f))
    const x = 'authors/' + id + '.xcf'
    if (altered && !sameFile(path.join(workerDir(id), 'source.png'), selected))
      throw new Error('返修交稿与已验收的工作室原稿不一致 ' + id)
    const master = altered ? path.join(workerDir(id), 'master.xcf') : path.join(source, x)
    if (altered || fs.existsSync(master)) {
      fs.mkdirSync(path.join(output, 'authors'), { recursive: true })
      fs.copyFileSync(master, path.join(output, x))
    }
  }
  writeJsonAtomic(path.join(staging, 'production.json'), { kind, cells, jobs, changed })
  if (!changed.length || members.some((m) => m.goals.feedback && !changed.includes(m.id)))
    throw new UnsafeCandidate('未改变画面或未处理反馈的格')
  // Check every changed original before dispatching any independent review.
  for (const id of changed) {
    const image = decodePng(fs.readFileSync(path.join(output, 'originals', id + '.png')))
    try {
      project(spec, image)
    } catch (cause) {
      if (!(cause instanceof MatteError)) throw cause
      throw new UnsafeCandidate('候选无法配准 ' + id + ' · ' + cause.message, { cause })
    }
  }
  return output
}
