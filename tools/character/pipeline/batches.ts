import type { Decision } from './signoff.ts'
import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import { readJson, writeJsonAtomic, copyTree, sameTree } from '../shared/files.ts'
import { isPlainObject } from '../contracts/manifest-boundary.ts'
import type { AgentContext } from '../agent/tasks.ts'
import { inspectionGroups } from '../design/inspection.ts'
import { buildGateVerdict, readGateReport, writeVerdictFiles, type GateReport } from '../review/verdict.ts'
import { observationChecks, type GateBudget } from '../contracts/manifest.ts'
import type { Limits } from '../design/brief.ts'
import { compareDesign } from '../design/choice.ts'
import { createDesigns } from '../design/macro.ts'
import { compareRepair } from '../design/micro.ts'
import { evaluateDesign, type ReviewRecord } from '../design/evaluate.ts'
import { requirementProjection } from '../review/requirements.ts'
import { produceRevision, type Plan } from '../design/revision.ts'
import { UnsafeCandidate } from '../design/jobs.ts'
import type { DesignRound } from '../design/types.ts'

type Mode = 'initial' | 'repair' | 'explore'
type Version = {
  id: string
  parent: string | null
  accepted: boolean
  passed: boolean
  reason: string
  reviewed: boolean
}
export type BatchRecord = {
  name: string
  folder: string
  mode: Mode
  versions: Version[]
  winner: string | null
  pending: string[]
  feedback?: Decision
}
export type Portfolio = ReturnType<typeof portfolio> & { readonly approved?: string }

// A branch leaves the queue only when an accepted version supersedes it.
// Rejected candidates and work on other branches leave its current tip intact.
function pendingAfter(prior: readonly string[], versions: readonly Version[]) {
  const pending = new Set(prior)
  for (const version of versions) {
    if (!version.accepted) continue
    if (version.parent !== null) pending.delete(version.parent)
    if (!version.passed) pending.add(version.id)
  }
  return [...pending]
}

export function portfolio(root: string, batches: BatchRecord[]) {
  const versions = new Map<string, ReviewRecord[]>(),
    rejected = new Map<string, string[]>(),
    receipts: string[] = [],
    archives: { work: string; evidence: string; sealed: string }[] = []
  let repairs = 0,
    explored = 0
  let pending: string[] = []
  for (const [i, b] of batches.entries()) {
    if (
      !isPlainObject(b) ||
      !Array.isArray(b.versions) || !b.versions.length ||
      !['initial', 'repair', 'explore'].includes(b.mode) ||
      (i === 0) !== (b.mode === 'initial')
    )
      throw new Error('设计批次顺序错误')
    const name =
      b.mode === 'initial' ? 'initial' : b.mode === 'repair' ? 'repair-' + ++repairs : 'explore-' + ++explored
    if (name !== b.name || !/^attempt-[a-zA-Z0-9]+$/.test(b.folder)) throw new Error('设计批次路径无效')
    const base = path.join(root, 'design', name, b.folder)
    const dir = path.join(base, 'evidence')
    const sealed = path.join(base, 'sealed')
    if (!sameTree(dir, sealed) || !equal(readJson(path.join(dir, 'batch.json')), b))
      throw new Error('设计候选快照或签收记录已变化 ' + name)
    archives.push({
      work: path.join(root, 'design', name, 'work'),
      evidence: path.join(dir, 'receipts'),
      sealed: path.join(sealed, 'receipts'),
    })
    for (const [j, v] of b.versions.entries()) {
      const id = name + '-' + (j + 1)
      if (
        !isPlainObject(v) ||
        v.id !== id ||
        typeof v.reviewed !== 'boolean' ||
        typeof v.accepted !== 'boolean' ||
        typeof v.passed !== 'boolean' ||
        (v.parent === null) !== (b.mode === 'initial') ||
        (v.parent !== null && !versions.has(v.parent))
      )
        throw new Error('候选来源不符')
      if (!v.reviewed) {
        if (v.accepted || v.passed) throw new Error('未审候选不能采纳')
        continue
      }
      const prior = v.parent === null ? [] : versions.get(v.parent)!
      const folder = path.join(dir, id)
      const report = readGateReport(path.join(folder, 'verdict/verdict.json'), prior.at(-1)?.report)
      if (
        report.gate !== 'Art Design' ||
        report.coverage !== 'full' ||
        report.round !== prior.length + 1 ||
        report.budget.repairs !== repairs ||
        report.budget.explored !== explored ||
        report.passed !== v.passed
      )
        throw new Error('候选裁决不符')
      if ((b.mode === 'explore' || b.feedback) && !v.passed && !v.accepted && !report.assessment)
        throw new Error('候选缺少旧稿漏报核对，不能直接交接')
      if (v.accepted) versions.set(id, [...prior, { out: path.join(folder, 'out'), report }])
      const proof = path.join(dir, 'receipts', 'candidates', id)
      if (!v.accepted && b.mode === 'repair' && v.parent && !b.feedback) {
        const folders = rejected.get(v.parent) ?? []
        folders.push(path.join(proof, 'micro_compare'))
        rejected.set(v.parent, folders)
      }
      receipts.unshift(path.join(proof, 'review'))
    }
    if (b.winner !== null && !versions.get(b.winner)?.at(-1)?.report.passed) throw new Error('获选稿无通过凭据')
    pending = pendingAfter(pending, b.versions)
    if (!equal(b.pending, pending)) throw new Error('未结稿件来源不符')
  }
  const last = batches.at(-1)
  const winner = last?.winner ?? null
  return {
    versions,
    rejected,
    receipts,
    archives,
    winner,
    pending,
    repairs,
    explored,
  }
}

// One planning call, five independent readers per cell, grouping, history
// and cross-cell checks. A local edit still requires a full set review.
function plannedReviewReserve(plan: Plan) {
  const count = plan.brief.spec.cells.length
  const cross = inspectionGroups(plan.brief.spec).filter((g) => g.length > 1).length
  return 1 + 7 * count + cross
}

export function explorationReserve(plan: Plan) {
  // One worker and two presentation orders for each authorized cell.
  return plannedReviewReserve(plan) + 3 * plan.explorations.length
}

export function alternativeRepairReserve(plan: Plan, prior: Portfolio) {
  // A competing branch may differ from the incumbent in every cell.
  // Only the worker and repair comparison are limited to affected cells.
  const fullSet = plannedReviewReserve(plan) + 2 * plan.brief.spec.cells.length
  return prior.pending.reduce((sum, id) => {
    const { report } = prior.versions.get(id)!.at(-1)!
    const targets = new Set(report.dedupedDefects.map((d) => d.trigger))
    return sum + fullSet + 2 * targets.size
  }, 0)
}

// The initial PASS remains immutable. When the independent history reader
// confirms a shared issue, open a separate correction against the *old*
// pixels. Do not import unrelated regressions from a rejected challenger.
function sharedFindings(report: GateReport) {
  const matches = new Map(
    report.assessment?.findings
      .filter((f) => f.origin === 'previously_visible')
      .map((f) => [f.current, f.evidence]),
  )
  const shared = report.dedupedDefects
    .flatMap((d) => observationChecks(d))
    .flatMap((d) => {
      const proof = matches.get(d.id)
      if (!proof) return []
      matches.delete(d.id)
      return [
        {
          ...d,
          // Retain the observing role for evidence selection, but keep the
          // challenger's images separate from the old pixels under review.
          evidence: [...d.evidence.filter((e) => e.kind === 'note'), { kind: 'note' as const, text: proof }],
        },
      ]
    })
  if (matches.size) throw new Error('旧稿复核依据没有对应的确证观察')
  return shared
}

export function batchName(mode: Mode, prior: Portfolio) {
  if (mode === 'initial') return 'initial'
  return mode + '-' + (mode === 'repair' ? prior.repairs + 1 : prior.explored + 1)
}

export async function runBatch(opts: {
  root: string
  ctx: AgentContext
  plan: Plan
  prior: Portfolio
  mode: Mode
  feedback?: Decision
  limits: Limits
  views: DesignRound['views']
}): Promise<BatchRecord> {
  const { root, ctx, plan, prior, mode, limits, views, feedback } = opts
  const budget: GateBudget = {
    repairs: prior.repairs + (mode === 'repair' ? 1 : 0),
    maxRepairs: limits.design,
    explored: prior.explored + (mode === 'explore' ? 1 : 0),
    maxExplorations: limits.exploration,
  }
  const name = batchName(mode, prior)
  const batch = path.join(root, 'design', name)
  const work = path.join(batch, 'work')
  fs.mkdirSync(work, { recursive: true })
  const base = fs.mkdtempSync(path.join(batch, 'attempt-')),
    dir = path.join(base, 'evidence')
  fs.mkdirSync(dir)
  let winner = prior.winner
  const parents = feedback
    ? [feedback.candidate]
    : mode === 'initial'
      ? []
      : mode === 'explore'
        ? [winner!]
        : prior.pending
  const initial = mode === 'initial' ? await createDesigns(ctx, path.join(work, 'inputs'), plan.brief) : []
  const n = initial.length || parents.length
  if (!n) throw new Error('没有可供设计审校的原稿')
  const versions: Version[] = []
  const reviews = new Map(prior.versions)
  const reusable = [...prior.receipts]
  const eligible: string[] = []
  for (let i = 0; i < n; i++) {
    ctx.signal?.throwIfAborted()
    const id = name + '-' + (i + 1),
      parent = parents[i] ?? null
    const previous = parent ? reviews.get(parent) : []
    if (!previous) throw new Error('设计分支不存在')
    const last = previous.at(-1)?.out
    const candidate = path.join(dir, id)
    const here = path.join(work, 'candidates', id)
    const review = path.join(here, 'review')
    const history = requirementProjection(previous.map((r) => r.report))
    const requirements = {
      ...history.requirements,
      ...(feedback ? { feedback: feedback.edits } : {}),
    }
    fs.mkdirSync(candidate)
    let input: string
    try {
      input =
        mode === 'initial'
          ? initial[i]
          : await produceRevision(
              ctx, plan, here, candidate, last!, requirements, mode,
              mode === 'repair' && !feedback ? prior.rejected.get(parent!) ?? [] : [],
            )
    } catch (error) {
      if (!(error instanceof UnsafeCandidate)) throw error
      versions.push({ id, parent, passed: false, reviewed: false, accepted: false, reason: error.message })
      ctx.emit('保留原稿 · ' + error.message)
      continue
    }
    const context: AgentContext = { ...ctx, priorReviews: { work: review, sealed: reusable } }
    const round = previous.length + 1
    const result = await evaluateDesign(
      {
        ctx: context,
        brief: plan.brief,
        round,
        dir: review,
        out: path.join(candidate, 'out'),
        previous: last,
        source: input,
        requirements,
        views,
      },
      previous,
      history.byCell,
      budget,
    )
    reusable.unshift(review)
    const { report } = result
    const regression = report.changes.regressed.length > 0
    let accepted = true,
      reason = '完整独立审查'
    if (mode === 'repair') {
      accepted =
        !regression &&
        (await compareRepair(ctx, here, plan.brief, last!, result.out, requirements, previous[0].out))
      reason = accepted ? '修复有改善且未见退步' : '改进不确定或发生回归，保留父版本'
    }
    if ((mode === 'explore' || feedback) && !report.passed) {
      accepted = false
      reason = '候选未通过独立审校，保留合格稿'
      const shared = sharedFindings(report)
      if (shared.length) {
        reason = '历史复核确认旧稿漏报，保留原始像素并重开设计验收'
        ctx.emit(reason)
        versions.push({ id, parent, accepted, passed: false, reason, reviewed: true })
        const reopened = name + '-' + (versions.length + 1)
        const correction = path.join(dir, reopened)
        copyTree(last!, path.join(correction, 'out'))
        const corrected = buildGateVerdict({
          gate: 'Art Design',
          actorName: plan.brief.spec.name,
          round,
          budget,
          coverage: 'full',
          preferences: [],
          previous: previous.at(-1)!.report,
          evidenceBaseDir: correction,
          defects: shared,
        })
        writeVerdictFiles(path.join(correction, 'verdict'), corrected)
        writeJsonAtomic(path.join(correction, 'origin.json'), { comparedWith: id, assessment: report.assessment })
        versions.push({ id: reopened, parent, accepted: true, passed: false, reason, reviewed: true })
        winner = null
        continue
      }
    }
    versions.push({ id, parent, accepted, passed: report.passed, reason, reviewed: true })
    if (accepted) {
      reviews.set(id, [...previous, result])
      if (report.passed) eligible.push(id)
    }
  }
  // Every challenger is checked as a complete set before comparing it
  // with the incumbent. No production notes or history enter comparison.
  for (const id of eligible) {
    if (!winner) {
      winner = id
      continue
    }
    const current = winner
    const answer = await compareDesign(
      ctx,
      path.join(work, 'choices', id),
      plan.brief,
      reviews.get(current)!.at(-1)!.out,
      reviews.get(id)!.at(-1)!.out,
    )
    const v = versions.find((v) => v.id === id)!
    v.reason = answer.reason
    if (answer.adopt) winner = id
    ctx.emit('综合择优 ' + current + ' / ' + id + ' → ' + winner)
  }
  const record: BatchRecord = {
    name,
    mode,
    folder: path.basename(base),
    versions,
    ...(feedback ? { feedback } : {}),
    pending: pendingAfter(prior.pending, versions),
    winner,
  }
  writeJsonAtomic(path.join(dir, 'batch.json'), record)
  copyTree(work, path.join(dir, 'receipts'))
  copyTree(dir, path.join(base, 'sealed'))
  return record
}
