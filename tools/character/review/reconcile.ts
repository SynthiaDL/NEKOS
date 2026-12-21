import { isPlainObject, requireNonEmptyString as text } from '../contracts/manifest-boundary.ts'
import type { Defect } from '../contracts/manifest.ts'

function finding(row: Record<string, unknown>) {
  const current = text(row.current, 'current')
  const evidence = text(row.evidence, '复核证据')
  const { origin } = row
  if (origin === 'same') return { current, evidence, origin, previous: text(row.previous, 'previous') } as const
  if (row.previous !== null || (origin !== 'new' && origin !== 'previously_visible' && origin !== 'uncertain'))
    throw new Error('不合法的新增归因 ' + current)
  return { current, evidence, origin, previous: null } as const
}

function omission(row: Record<string, unknown>) {
  const previous = text(row.previous, 'previous')
  const evidence = text(row.evidence, '验收证据')
  const { status } = row
  if (status !== 'still_present' && status !== 'resolved') throw new Error('历史缺陷未能复查 ' + previous)
  return { previous, status, evidence } as const
}

export function readAssessment(raw: unknown) {
  if (!isPlainObject(raw) || !Array.isArray(raw.findings) || !Array.isArray(raw.omissions))
    throw new Error('缺少跨轮复核记录')
  const findings = raw.findings.map((row: unknown) => {
    if (!isPlainObject(row)) throw new Error('无效复核记录')
    return { ...finding(row), title: text(row.title, 'title'), proposed: text(row.proposed, 'proposed') }
  })
  const omissions = raw.omissions.map((row: unknown) => {
    if (!isPlainObject(row)) throw new Error('无效验收记录')
    return { ...omission(row), title: text(row.title, 'title') }
  })
  return { summary: text(raw.summary, 'summary'), findings, omissions }
}

export function reconcile(raw: unknown, previous: ReadonlyMap<string, Defect>, open: Set<string>, current: Defect[]) {
  if (
    !isPlainObject(raw) ||
    raw.completed !== true ||
    !Array.isArray(raw.findings) ||
    !Array.isArray(raw.omissions) ||
    Object.keys(raw).some((k) => !['completed', 'summary', 'findings', 'omissions'].includes(k))
  ) {
    throw new Error('独立跨轮复查未完成 ' + (isPlainObject(raw) ? String(raw.summary) : ''))
  }
  const outstanding = new Set(open)
  // A reviewer can group the reference defect and the edited symptom into
  // one root. Bind each observation before regrouping by historical identity.
  const observations = current.filter((d) => d.reproduced)
  const ids = new Map(observations.map((d) => [d.id, d]))
  if (ids.size !== observations.length) throw new Error('本轮缺陷 ID 重复，无法复核')
  const mappings = new Map<string, string>()
  const findings = raw.findings.map((v: unknown) => {
    if (!isPlainObject(v) || Object.keys(v).some((k) => !['current', 'origin', 'previous', 'evidence'].includes(k)))
      throw new Error('跨轮核对记录无效')
    const item = finding(v)
    const key = item.current
    const entry = ids.get(key)
    if (!entry || !ids.delete(key)) throw new Error('未知或重复的本轮缺陷 ' + key)
    if (item.origin === 'same') {
      const old = item.previous
      if (
        !previous.has(old) ||
        (previous.has(entry.rootCauseId) &&
          old !== entry.rootCauseId &&
          observations.filter((d) => d.rootCauseId === entry.rootCauseId).length === 1)
      )
        throw new Error('未知或冲突的历史根因 ' + old)
      outstanding.delete(old)
      mappings.set(key, old)
    } else if (previous.has(entry.rootCauseId)) throw new Error('不合法的新增归因 ' + key)
    return { ...item, title: entry.title, proposed: entry.rootCauseId }
  })
  const defects = current.map((d) => ({ ...d, rootCauseId: mappings.get(d.id) ?? d.rootCauseId }))
  const omissions = raw.omissions.map((v: unknown) => {
    if (!isPlainObject(v) || Object.keys(v).some((k) => !['previous', 'status', 'evidence'].includes(k)))
      throw new Error('缺少验收结论')
    const item = omission(v)
    const old = previous.get(item.previous)
    if (!old || !outstanding.delete(item.previous)) throw new Error('未知或重复的历史验收 ' + item.previous)
    if (item.status === 'still_present')
      defects.push({ ...old, source: 'recheck', evidence: [{ kind: 'note', text: item.evidence }] })
    return { ...item, title: old.title }
  })
  if (ids.size || outstanding.size)
    throw new Error('跨轮复核遗漏根因 ' + [...ids.keys(), ...outstanding].join(','))
  return { defects, assessment: { summary: text(raw.summary, 'summary'), findings, omissions } }
}
