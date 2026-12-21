import path from 'node:path'
import { isPlainObject } from '../contracts/manifest-boundary.ts'
import type { Defect } from '../contracts/manifest.ts'
import type { RequirementCheck } from './requirements.ts'

// The file locations and permanent IDs are host provenance. A reviewer
// needs only the images, triggers, notes and unambiguous local references.
export function reviewAliases(
  prior: ReadonlyMap<string, Defect>,
  active: Set<string>,
  now: Defect[],
  checks: ReadonlyMap<string, RequirementCheck[]>,
) {
  const roots = new Map<string, string>()
  const ids = new Map<string, string>()
  function rootAlias(root: string) {
    const known = roots.get(root)
    if (known) return known
    const alias = 'R' + (roots.size + 1)
    roots.set(root, alias)
    return alias
  }
  const previous = [...prior.keys()].map((root) => {
    const items = checks.get(root)
    if (!items?.length) throw new Error('缺少历史根因的验收依据 ' + root)
    // Original IDs remain in the host ledger. Distinct conditions are
    // projected even when several reviewers share the same root.
    return {
      rootCauseId: rootAlias(root),
      checks: items.map(({ trigger, title, acceptance, technicalBoundary, notes }) => ({
        trigger,
        title,
        acceptance,
        technicalBoundary,
        notes,
      })),
    }
  })
  const resolve = (table: Map<string, string>, id: unknown) => {
    const key = typeof id === 'string' && table.get(id)
    if (!key) throw new Error('未知的复核编号 ' + id)
    return key
  }
  const open = [...active].map((id) => resolve(roots, id))
  const known = new Map([...roots].map(([key, value]) => [value, key]))
  const defects = now.map((d, i) => {
    const id = 'C' + (i + 1)
    ids.set(id, d.id)
    return {
      id,
      rootCauseId: rootAlias(d.rootCauseId),
      title: d.title,
      trigger: d.trigger,
      acceptance: d.acceptance,
      evidence: d.evidence.map((e) => (e.kind === 'note' ? e.text : (e.caption ?? path.basename(e.path)))),
      technicalBoundary: d.technicalBoundary || undefined,
      reproduced: d.reproduced,
    }
  })
  return {
    previous: { roots: previous, open },
    current: { defects },
    decode(reply: unknown) {
      if (!isPlainObject(reply) || !Array.isArray(reply.findings) || !Array.isArray(reply.omissions))
        throw new Error('无效的复核回执')
      return {
        ...reply,
        findings: reply.findings.map((v) => ({
          ...v,
          current: resolve(ids, v.current),
          previous: v.previous === null ? null : resolve(known, v.previous),
        })),
        omissions: reply.omissions.map((v) => ({ ...v, previous: resolve(known, v.previous) })),
      }
    },
  }
}
