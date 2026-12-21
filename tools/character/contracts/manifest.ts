// Review evidence, repair budgets and verdicts.
import { isDeepStrictEqual } from 'node:util'
import {
  isPlainObject,
  requireNonEmptyString,
  requireBoolean,
  requirePositiveInt,
  requireNonNegInt,
  validatePreferences,
  type Preference,
} from './manifest-boundary.ts'
export type { Preference } from './manifest-boundary.ts'

export function repairLimit(value: unknown, field: string) {
  if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < 0 || value >= Number.MAX_SAFE_INTEGER)
    throw new RangeError(field + ' 必须是非负整数，且加上初审后的总轮次必须是安全整数')
  return value
}

export type Evidence =
  | { kind: 'image' | 'file'; path: string; caption?: string; text?: never }
  | { kind: 'note'; text: string; path?: never; caption?: never }
export interface Defect {
  id: string
  domain: string
  rootCauseId: string
  title: string
  trigger: string
  evidence: Evidence[]
  acceptance: string
  reproduced: boolean
  source: string
  technicalBoundary?: string
}
export interface MergedDefect extends Defect {
  mergedIds: string[]
  sources: string[]
  observations: Array<Omit<Defect, 'rootCauseId' | 'reproduced' | 'evidence'> & { evidenceRefs: number[] }>
}

export interface GateBudget {
  repairs: number
  maxRepairs: number
  explored: number
  maxExplorations: number
}

export function gateBudget(raw: unknown): GateBudget {
  if (!isPlainObject(raw)) throw new Error('缺少审校预算')
  for (const key of Object.keys(raw))
    if (!['repairs', 'maxRepairs', 'explored', 'maxExplorations'].includes(key))
      throw new Error('未知审校预算字段 ' + key)
  const repairs = requireNonNegInt(raw.repairs, 'repairs')
  const explored = requireNonNegInt(raw.explored, 'explored')
  const maxRepairs = repairLimit(raw.maxRepairs, 'maxRepairs')
  const maxExplorations = repairLimit(raw.maxExplorations, 'maxExplorations')
  if (repairs > maxRepairs || explored > maxExplorations) throw new RangeError('超出返修或探索预算')
  return { repairs, maxRepairs, explored, maxExplorations }
}

export interface GateInput {
  gate: string
  round: number
  budget: GateBudget
  coverage: 'full' | 'preflight'
  preferences: readonly Preference[]
  defects: readonly Defect[]
}

function evidenceItem(ev: unknown, field: string): Evidence {
  if (!isPlainObject(ev)) throw new TypeError(field + ' 必须是证据对象')
  if (ev.kind === 'note' && Object.keys(ev).every((k) => k === 'kind' || k === 'text'))
    return { kind: ev.kind, text: requireNonEmptyString(ev.text, field + '.text') }
  if (
    (ev.kind === 'image' || ev.kind === 'file') &&
    Object.keys(ev).every((k) => ['kind', 'path', 'caption'].includes(k))
  )
    return {
      kind: ev.kind,
      path: requireNonEmptyString(ev.path, field + '.path'),
      ...('caption' in ev ? { caption: requireNonEmptyString(ev.caption, field + '.caption') } : {}),
    }
  throw new TypeError(field + ' 证据格式无效')
}

const defectFields: (keyof Defect)[] = [
  'id', 'domain', 'rootCauseId', 'title', 'trigger', 'evidence', 'acceptance', 'reproduced', 'source', 'technicalBoundary',
]
export function validateDefect(d: unknown, field = 'defect'): Defect {
  if (!isPlainObject(d)) throw new TypeError(field + ' 必须是对象')
  for (const k of Object.keys(d))
    if (!defectFields.some((name) => k === name)) throw new Error(field + ' 未知缺陷字段 ' + k)
  if (!Array.isArray(d.evidence) || !d.evidence.length) throw new TypeError(field + '.evidence 必须是非空证据列表')
  return {
    id: requireNonEmptyString(d.id, field + '.id'),
    domain: requireNonEmptyString(d.domain, field + '.domain'),
    rootCauseId: requireNonEmptyString(d.rootCauseId, field + '.rootCauseId'),
    title: requireNonEmptyString(d.title, field + '.title'),
    trigger: requireNonEmptyString(d.trigger, field + '.trigger'),
    evidence: d.evidence.map((ev, i) => evidenceItem(ev, field + '.evidence[' + i + ']')),
    acceptance: requireNonEmptyString(d.acceptance, field + '.acceptance'),
    reproduced: requireBoolean(d.reproduced, field + '.reproduced'),
    source: requireNonEmptyString(d.source, field + '.source'),
    ...('technicalBoundary' in d
      ? { technicalBoundary: requireNonEmptyString(d.technicalBoundary, field + '.technicalBoundary') }
      : {}),
  }
}

// Group only explicit root assignments. Keep captions and each original acceptance check.
function groupDefects(defects: Defect[]) {
  const grouped = new Map<string, MergedDefect>()
  const ids = new Set<string>()
  for (const d of defects) {
    if (ids.has(d.id)) throw new Error('观察编号重复 ' + d.id)
    ids.add(d.id)
    if (!d.reproduced) continue
    const group: MergedDefect = grouped.get(d.rootCauseId) ?? {
      ...d, mergedIds: [], sources: [], evidence: [], observations: [],
    }
    if (group.trigger !== d.trigger) throw new Error('不同格的观察不能共用根因 ' + d.rootCauseId)
    group.mergedIds.push(d.id)
    if (!group.sources.includes(d.source)) group.sources.push(d.source)
    const { evidence, rootCauseId, reproduced, ...observation } = d
    const evidenceRefs = evidence.map((ev) => {
      const index = group.evidence.findIndex((stored) => isDeepStrictEqual(ev, stored))
      return index < 0 ? group.evidence.push(ev) - 1 : index
    })
    group.observations.push({ ...observation, evidenceRefs })
    if (d.technicalBoundary && !group.technicalBoundary) group.technicalBoundary = d.technicalBoundary
    grouped.set(rootCauseId, group)
  }
  return [...grouped.values()]
}

// A sealed group must round-trip to the exact record built from its observations.
export function observationChecks(raw: unknown, field = 'defect'): Defect[] {
  if (!isPlainObject(raw) || !Array.isArray(raw.observations) || !raw.observations.length)
    throw new Error(field + ' 归并裁决缺少原始观察')
  const { evidence, rootCauseId } = raw
  if (!Array.isArray(evidence)) throw new Error(field + ' 缺少证据表')
  const rows = raw.observations.map((row: unknown, i: number) => {
    if (!isPlainObject(row) || !Array.isArray(row.evidenceRefs)) throw new Error(field + ' 观察缺少证据引用')
    const { evidenceRefs, ...observation } = row
    const items = evidenceRefs.map((index: unknown) => {
      if (typeof index !== 'number' || !Number.isSafeInteger(index) || index < 0 || index >= evidence.length)
        throw new Error(field + ' 观察证据越界')
      return evidence[index]
    })
    return validateDefect(
      { ...observation, rootCauseId, reproduced: true, evidence: items },
      field + '.observations[' + i + ']',
    )
  })
  if (!isDeepStrictEqual(groupDefects(rows)[0], raw)) throw new Error(field + ' 归并记录与原始观察不一致')
  return rows
}

type GateDecision =
  | { passed: true; result: 'PASS'; action: 'pass' }
  | { passed: false; result: 'FAIL'; action: 'return_to_producer' | 'escalate_to_human' }

export function evaluateGate(input: GateInput) {
  const gate = requireNonEmptyString(input.gate, 'gate')
  const round = requirePositiveInt(input.round, 'round')
  const budget = gateBudget(input.budget)
  const { coverage } = input
  if (coverage !== 'full' && coverage !== 'preflight') throw new Error('未声明审校覆盖范围')
  const preferences = validatePreferences(input.preferences)
  if (!Array.isArray(input.defects)) throw new TypeError('缺少审校缺陷记录')
  const defects = input.defects.map((d, i) => validateDefect(d, 'defects[' + i + ']'))
  const dedupedDefects = groupDefects(defects)
  if (coverage !== 'full' && !dedupedDefects.length) throw new Error('审校未完成，不能放行')
  const decision: GateDecision = !dedupedDefects.length
    ? { passed: true, result: 'PASS', action: 'pass' }
    : {
        passed: false,
        result: 'FAIL',
        action: budget.repairs >= budget.maxRepairs ? 'escalate_to_human' : 'return_to_producer',
      }
  return {
    gate, round, budget, coverage,
    ...decision,
    counts: { defects: dedupedDefects.length, preferences: preferences.length },
    preferences,
    totalRawDefects: defects.length,
    dedupedDefects,
    unreproducedDropped: defects.filter((d) => !d.reproduced),
  }
}
