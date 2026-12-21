import test from 'node:test'
import assert from 'node:assert/strict'
import { observationChecks, type Defect } from './contracts/manifest.ts'
import { buildGateVerdict, type GateReport } from './review/verdict.ts'
import { renderEscalation, renderReviewReportHtml } from './human/report.ts'
import { requirementProjection } from './review/requirements.ts'
import { reviewAliases } from './review/history.ts'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { makeRectPng } from './test-fixtures/png.ts'

function report(
  defects: Defect[],
  previous?: GateReport,
  coverage: 'full' | 'preflight' = 'full',
  evidenceBaseDir = process.cwd(),
) {
  const round = previous ? previous.round + 1 : 1
  return buildGateVerdict({
    gate: 'Art Design', actorName: 'actor', evidenceBaseDir, previous, coverage, round,
    budget: { repairs: round - 1, maxRepairs: round - 1, explored: 0, maxExplorations: 0 },
    defects, preferences: [],
  })
}

const issue = (id: string, acceptance: string, root = 'cuff'): Defect => ({
  id,
  rootCauseId: root,
  trigger: 'neutral_blue',
  title: 'sleeve',
  source: 'a',
  domain: 'garment',
  acceptance,
  reproduced: true,
  evidence: [{ kind: 'note', text: 'missing pixel' }],
})

test('设计归并后可寻址每条验收条件、同图不同图注与原始证据', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-proof-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  fs.mkdirSync(path.join(dir, 'private'))
  fs.writeFileSync(path.join(dir, 'private/proof.png'), makeRectPng(16, 16, [2, 2, 14, 14]).buf)
  const left = issue('left', 'close left'),
    right = issue('right', 'close right')
  right.source = 'b'
  right.technicalBoundary = 'original size'
  left.evidence.push({ kind: 'image', path: 'private/proof.png', caption: 'same path A' })
  right.evidence.push({ kind: 'image', path: 'private/proof.png', caption: 'same path B' })
  const verdict = report([left, right], undefined, 'full', dir)
  const [root] = verdict.dedupedDefects
  assert.equal(verdict.counts.defects, 1)
  assert.equal(root.evidence.length, 3)
  assert.deepEqual(
    root.observations.map((v) => v.evidenceRefs),
    [
      [0, 1],
      [0, 2],
    ],
  )
  assert.deepEqual(observationChecks(root), [left, right])
  assert.deepEqual(report(observationChecks(root), undefined, 'full', dir), verdict)
  const { requirements: { open, preserve }, byCell } = requirementProjection([verdict])
  assert.deepEqual(byCell.get('neutral_blue')?.get('cuff'), left)
  assert.deepEqual(preserve, [])
  assert.deepEqual(
    open[0].checks.map((v) => v.acceptance),
    ['close left', 'close right'],
  )
  assert.deepEqual(
    open[0].checks.map((v) => v.trigger),
    ['neutral_blue', 'neutral_blue'],
  )
  const aliases = reviewAliases(
    new Map([['cuff', left]]),
    new Set(['cuff']),
    [],
    new Map([['cuff', open[0].checks]]),
  )
  assert.match(JSON.stringify(aliases.previous), /close right/)
  assert(!JSON.stringify(aliases.previous).includes('private'))
})

test('归并观察漏项、改写来源或证据错位被拒绝', () => {
  const root = report([issue('l', 'one'), issue('r', 'two')]).dedupedDefects[0]
  const missing = structuredClone(root)
  missing.observations.pop()
  assert.throws(() => observationChecks(missing), /不一致/)
  const wrong = structuredClone(root)
  wrong.observations[1].source = 'foreign'
  assert.throws(() => observationChecks(wrong), /不一致/)
  const broken = structuredClone(root)
  broken.observations[1].evidenceRefs = [12]
  assert.throws(() => observationChecks(broken), /越界/)
  const empty = structuredClone(root)
  empty.observations[1].evidenceRefs = []
  assert.throws(() => observationChecks(empty), /非空证据/)
})

test('跨轮只共享完全相同的条件，修好转保留，复发重新进入待修，预检不得销账', () => {
  const a = report([issue('a', 'left'), issue('b', 'left'), issue('c', 'right'), issue('d', 'left', 'second')])
  const b = report([issue('e', 'canvas', 'preflight')], a, 'preflight')
  const c = report([issue('f', 'left', 'second')], b)
  const d = report([issue('g', 'fingers')], c)
  const { requirements: initial } = requirementProjection([a])
  assert.equal(initial.open.length, 2)
  assert.equal(initial.open[0].checks.length, 2)
  assert.deepEqual(
    initial.open[0].checks[0].observations.map((v) => v.id),
    ['a', 'b'],
  )
  assert.deepEqual(initial.open[0].checks[0].notes, ['missing pixel'])
  assert.equal(requirementProjection([a, b]).requirements.open.length, 3)
  assert.deepEqual(
    requirementProjection([a, b, c]).requirements.preserve.map((v) => v.rootCauseId),
    ['cuff', 'preflight'],
  )
  const { requirements: latest, byCell } = requirementProjection([a, b, c, d])
  const prior = byCell.get('neutral_blue')!
  assert.deepEqual([...prior.values()].map((row) => row.id), ['g', 'f', 'e'])
  assert.deepEqual(
    latest.open[0].checks.map((v) => v.acceptance),
    ['left', 'right', 'fingers'],
  )
  assert.deepEqual(
    latest.preserve[0].checks[0].observations.map((v) => v.round),
    [1, 3],
  )
  assert.throws(() => requirementProjection([a, a]), /顺序/)
  assert.throws(() => requirementProjection([a, { ...b, history: { ...b.history, open: ['bogus'] } }]), /不符/)
  const missing = report([], a)
  assert(Reflect.deleteProperty(missing, 'history'))
  assert.throws(() => requirementProjection([a, missing]), /验收历史无效/)
})

test('每格复核只拿到本格最新一次的代表观察，修复或归并不丢失早期验收条件', () => {
  const original = issue('first', 'initial')
  const other = { ...issue('second', 'other pose', 'elbow'), trigger: 'wave_blue' }
  const first = report([original, other])
  const newer = { ...issue('third', 'front view'), source: 'micro_game' }
  const detail = issue('fourth', 'close view')
  const next = report([newer, detail], first)
  const { requirements, byCell } = requirementProjection([first, next])
  assert.deepEqual([...byCell.get('neutral_blue')!.values()], [newer])
  assert.deepEqual([...byCell.get('wave_blue')!.values()], [other])
  assert.deepEqual(requirements.open[0].checks.map((row) => row.acceptance), ['initial', 'front view', 'close view'])
  assert.deepEqual(requirements.preserve.map((r) => r.rootCauseId), ['elbow'])
})

test('拒绝缺失明细的合并记录，报告列出全部验收条件', () => {
  const current = report([issue('left', 'keep A'), { ...issue('right', 'keep B'), technicalBoundary: 'second condition' }])
  const old = structuredClone(current)
  assert(Reflect.deleteProperty(old.dedupedDefects[0], 'observations'))
  assert.throws(() => requirementProjection([old]), /缺少原始观察/)
  assert.deepEqual(current.technicalBoundaries, ['second condition'])
  for (const text of [renderReviewReportHtml(current, '.'), renderEscalation(current)]) {
    assert.match(text, /keep A/)
    assert.match(text, /keep B/)
  }
})

test('组内短编号可逆，不能用另一个观察冒充已知根因', () => {
  const d = {
    id: 'long-id',
    rootCauseId: 'orig',
    title: 'issue',
    evidence: [{ kind: 'image' as const, path: 'private/demo.png' }],
    source: 'grid',
    trigger: 'stand_blue',
    domain: 'art',
    acceptance: 'fixed',
    reproduced: true,
  }
  const prior = new Map([['orig', d]])
  const active = new Set(['orig'])
  const { open } = requirementProjection([report([{ ...d, evidence: [{ kind: 'note', text: 'evidence' }] }])]).requirements
  assert.throws(() => reviewAliases(prior, active, [d], new Map()), /缺少历史根因/)
  const refs = reviewAliases(prior, active, [d], new Map([['orig', open[0].checks]]))
  assert(!JSON.stringify(refs.current).includes('private'))
  assert(!JSON.stringify(refs.previous).includes('private'))
  assert.deepEqual(refs.decode({ findings: [{ current: 'C1', previous: 'R1' }], omissions: [] }).findings, [
    { current: d.id, previous: d.rootCauseId },
  ])
  assert.throws(() => refs.decode({ findings: [{ current: 'R1', previous: 'R1' }], omissions: [] }), /编号/)
})
