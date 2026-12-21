import type { GateReport } from './verdict.ts'
import { observationChecks, type Defect } from '../contracts/manifest.ts'
import { isPlainObject, requireNonEmptyString as text, requirePositiveInt } from '../contracts/manifest-boundary.ts'

export interface RequirementCheck {
  trigger: string
  title: string
  acceptance: string
  technicalBoundary?: string
  // A reference into the sealed verdict, never a private filesystem path.
  observations: { round: number; id: string; source: string }[]
  notes: string[]
}
export type RootRequirements = { rootCauseId: string; checks: RequirementCheck[] }
export type PriorObservations = ReadonlyMap<string, ReadonlyMap<string, Defect>>

// Input is the ordered verdict history of a single stage. Root identity
// comes exclusively from the review ledger. Only identical check text
// within the same root is shared; all of its evidence remains addressable.
export function requirementProjection(reports: readonly GateReport[]) {
  const groups = new Map<string, { representative: Defect; checks: Map<string, RequirementCheck> }>()
  let open = new Set<string>()
  let last = 0
  for (const report of reports) {
    if (!isPlainObject(report) || !Array.isArray(report.dedupedDefects)) throw new Error('缺少验收记录')
    const round = requirePositiveInt(report.round, 'round')
    if (round !== last + 1) throw new Error('验收记录顺序错误')
    last = round
    const current = new Set<string>()
    for (const record of report.dedupedDefects) {
      const rows = observationChecks(record)
      const root = rows[0].rootCauseId
      if (!rows[0].reproduced || current.has(root)) throw new Error('未确证或重复的验收根因 ' + root)
      current.add(root)
      const index = groups.get(root)?.checks ?? new Map<string, RequirementCheck>()
      // History needs the first observation from the latest occurrence.
      // Workers still receive every acceptance check from every occurrence.
      groups.set(root, { representative: rows[0], checks: index })
      for (const row of rows) {
        const { trigger, title, acceptance, technicalBoundary, id, source } = row
        const key = JSON.stringify([trigger, title, acceptance, technicalBoundary])
        const check: RequirementCheck = index.get(key) ?? {
          trigger,
          title,
          acceptance,
          ...(technicalBoundary ? { technicalBoundary } : {}),
          observations: [],
          notes: [],
        }
        check.observations.push({ round, id, source })
        for (const ev of row.evidence) {
          if (ev.kind === 'note' && !check.notes.includes(ev.text)) check.notes.push(ev.text)
        }
        index.set(key, check)
      }
    }
    if (!isPlainObject(report.history) || !Array.isArray(report.history.open)) throw new Error('验收历史无效')
    open = new Set(report.history.open.map((v: unknown) => text(v, 'history.open')))
    if (
      open.size !== report.history.open.length ||
      [...current].some((key) => !open.has(key)) ||
      [...open].some((key) => !groups.has(key)) ||
      (report.coverage === 'full' && open.size !== current.size)
    )
      throw new Error('未结验收依据与观察不符')
  }
  const requirements: { open: RootRequirements[]; preserve: RootRequirements[] } = { open: [], preserve: [] }
  const byCell = new Map<string, Map<string, Defect>>()
  for (const [rootCauseId, { representative, checks }] of groups) {
    const bucket = open.has(rootCauseId) ? requirements.open : requirements.preserve
    bucket.push({ rootCauseId, checks: [...checks.values()] })
    const history = byCell.get(representative.trigger) ?? new Map<string, Defect>()
    history.set(rootCauseId, representative)
    byCell.set(representative.trigger, history)
  }
  return { requirements, byCell }
}
