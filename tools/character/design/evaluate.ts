import fs from 'node:fs'
import path from 'node:path'

import { writeJsonAtomic } from '../shared/files.ts'
import { buildGateVerdict, writeVerdictFiles, type GateReport } from '../review/verdict.ts'
import { validateDefect, type Defect, type GateBudget } from '../contracts/manifest.ts'
import type { PriorObservations } from '../review/requirements.ts'
import { groupObservations } from '../review/group.ts'
import { reviewAliases } from '../review/history.ts'
import { parallel } from '../shared/scheduler.ts'
import { reconcile } from '../review/reconcile.ts'
import { ask } from '../agent/ask.ts'
import { designEvidence, requiresScreens, screenRole } from './evidence.ts'
import { inspectMacro } from './macro.ts'
import { inspectArtwork } from './micro.ts'
import { microInputs } from './registration.ts'
import { readDesignChoices } from './choices.ts'
import type { DesignRound } from './types.ts'

export type ReviewRecord = { out: string; report: GateReport }

export async function evaluateDesign(
  input: DesignRound,
  prior: ReviewRecord[],
  priorByCell: PriorObservations,
  budget: GateBudget,
): Promise<ReviewRecord> {
  const { out, ctx, brief, round, requirements } = input
  const dir = path.dirname(out)
  fs.mkdirSync(out, { recursive: true })
  const local = await inspectArtwork(input)
  microInputs(out, brief.spec)
  const macro = await inspectMacro(input)
  const original = readDesignChoices(out, brief)
  const choices = macro.choices.map((c) => {
    const source = original.get(c.cell)
    if (!source || source.camera !== c.camera) throw new Error('镜头和稿件不匹配')
    return { ...c, preserve: [...new Set([...source.preserve, ...c.preserve])] }
  })
  const known = new Set(brief.spec.cells.map((c) => c.id))
  if (known.size !== choices.length || new Set(choices.map((c) => c.cell)).size !== known.size)
    throw new Error('整批候选覆盖不全')
  writeJsonAtomic(path.join(out, 'choices.json'), choices)
  writeJsonAtomic(
    path.join(out, 'behaviors.json'),
    brief.behaviors.map(({ id, intent, usage, cells }) => ({ id, intent, usage, cells })),
  )
  writeJsonAtomic(path.join(dir, 'independent.json'), { local, macro })
  const findings = [...macro.defects, ...local.defects].map((v, i) => {
    const d = validateDefect(v)
    if (!known.has(d.trigger) || !d.reproduced) throw new Error('缺少样本绑定或未确证')
    return { ...d, id: 'design-' + round + '-' + (i + 1) }
  })
  const batches = [...known].map((id) => {
    const rows = findings.filter((d) => d.trigger === id)
    return { frames: [id], rows }
  })
  const grouped = await groupObservations(ctx, input.dir, batches)
  const checks = new Map([...requirements.open, ...requirements.preserve].map((r) => [r.rootCauseId, r.checks]))
  const pending = new Set(requirements.open.map((r) => r.rootCauseId))
  const results: ReturnType<typeof reconcile>[] = []
  await parallel(
    brief.spec.cells.map((cell, i) => ({ id: cell.id, i })),
    ctx.config.budget.concurrency,
    async ({ id, i }) => {
      const defects = grouped.filter((d) => d.trigger === id)
      const prev = priorByCell.get(id) ?? new Map<string, Defect>()
      const open = new Set([...prev.keys()].filter((k) => pending.has(k)))
      // Even a clean predecessor can contain a previously missed problem.
      if (!prior.length || (!open.size && !defects.length)) return
      const screens = requiresScreens(requirements, id) || findings.some((d) => d.trigger === id && screenRole(d.source))
      const indexed = designEvidence([prior[0].out, prior.at(-1)!.out, out], id, screens)
      const { first, last, current } = indexed
      const same = last === current
      const refs = reviewAliases(prev, open, defects, checks)
      const variables = {
        PREVIOUS: JSON.stringify(refs.previous),
        CURRENT: JSON.stringify(refs.current),
        VIEWS: JSON.stringify({
          cell: id,
          first,
          last,
          current,
          identicalToLast: same,
          screens: indexed.screens,
        }),
      }
      const evaluate = (raw: unknown) => {
        const decision = reconcile(refs.decode(raw), prev, open, defects)
        if (same && decision.assessment.omissions.some((o) => o.status === 'resolved'))
          throw new Error('画面未改动，无法确认修复 ' + id)
        return decision
      }
      results[i] = await ask(
        ctx,
        'design_history',
        path.join(input.dir, 'history', id),
        variables,
        indexed.images,
        evaluate,
      )
      indexed.verify()
    },
  )
  const decisions = results.filter(Boolean)
  const assessment = decisions.length
    ? {
        summary: decisions.map((r) => r.assessment.summary).join('\n'),
        findings: decisions.flatMap((r) => r.assessment.findings),
        omissions: decisions.flatMap((r) => r.assessment.omissions),
      }
    : undefined
  const defects = brief.spec.cells.flatMap(
    (c, i) => results[i]?.defects ?? grouped.filter((d) => d.trigger === c.id),
  )
  const report = buildGateVerdict({
    gate: 'Art Design',
    actorName: brief.spec.name,
    round,
    budget,
    coverage: 'full',
    previous: prior.at(-1)?.report,
    evidenceBaseDir: dir,
    assessment,
    defects,
    preferences: local.preferences,
  })

  const file = writeVerdictFiles(path.join(dir, 'verdict'), report).verdictPath
  writeJsonAtomic(path.join(dir, 'requirements.json'), requirements)
  ctx.emit(
    'Art Design ' +
      report.result +
      ' · ' +
      report.totalRawDefects +
      ' 条观察 · ' +
      report.counts.defects +
      ' 项 · ' +
      file,
  )
  return { out, report }
}
