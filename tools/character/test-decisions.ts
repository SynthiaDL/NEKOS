import { reconcile } from './review/reconcile.ts'
import assert from 'node:assert/strict'
import test from 'node:test'
import { type Defect, evaluateGate, validateDefect } from './contracts/manifest.ts'
import { buildGateVerdict, type GateReport } from './review/verdict.ts'
import { renderReviewReportHtml } from './human/report.ts'

const budget = { repairs: 0, maxRepairs: 0, explored: 0, maxExplorations: 0 }
const initial = { gate: 'Art Design', round: 1, budget, coverage: 'full', preferences: [], defects: [] } as const

function issue(root: string): Defect {
  return {
    id: root,
    source: 'micro_inspect',
    rootCauseId: root,
    title: '局部残边',
    domain: '画面轮廓',
    trigger: 'wave_blue',
    acceptance: '边缘完全贴合',
    reproduced: true,
    evidence: [{ kind: 'note', text: '轮廓外一个像素' }],
  }
}
const preference = { id: 'palette', domain: '配色', summary: '偏好暖色', reason: '主观风格' }
test('任意确证问题均 FAIL，主观偏好单列，不能掩盖缺陷', () => {
  const clean = evaluateGate({
    ...initial,
    preferences: [preference],
    defects: [{ ...issue('unconfirmed'), reproduced: false }],
  })
  assert.equal(clean.result, 'PASS')
  assert.deepEqual(clean.counts, { defects: 0, preferences: 1 })
  const bad = evaluateGate({
    ...initial,
    preferences: [preference],
    defects: [{ ...issue('edge'), technicalBoundary: '当前工艺限制' }],
  })
  assert.equal(bad.result, 'FAIL')
  assert.equal(bad.action, 'escalate_to_human')
  assert.equal(bad.budget.repairs, 0)
  const graded = { ...preference, severity: '审美' }
  assert.throws(() => evaluateGate({ ...initial, preferences: [graded] }), /未知偏好字段 severity/)
})

test('缺陷必须注明来源和根因，证据和技术边界拒绝隐式转换', () => {
  const valid = issue('edge')
  for (const [key, invalid] of [
    ['rootCauseId', false], ['source', []], ['technicalBoundary', 34], ['severity', '明显'],
    ['evidence', ['旧格式']], ['evidence', [{ kind: 'image', path: 'ev.png', caption: false }]],
  ] as const) {
    assert.throws(() => validateDefect({ ...valid, [key]: invalid }), new RegExp(key))
  }
  for (const key of ['source', 'rootCauseId']) {
    const missing = { ...valid }
    assert(Reflect.deleteProperty(missing, key))
    assert.throws(() => validateDefect(missing), new RegExp(key))
  }
  const other = { ...valid, id: 'other', trigger: 'rest' }
  assert.throws(() => evaluateGate({ ...initial, defects: [valid, other] }), /不同格/)
  assert.throws(() => evaluateGate({ ...initial, defects: [valid, valid] }), /观察编号重复/)
  assert.throws(() => evaluateGate({ ...initial, defects: [valid, { ...valid, reproduced: false }] }), /观察编号重复/)
  const merged = evaluateGate({ ...initial, defects: [valid] }).dedupedDefects
  assert.throws(() => evaluateGate({ ...initial, defects: merged }), /未知缺陷字段/)
})

test('跨轮追踪根因，预检短路不宣称视觉缺陷已修复', () => {
  const dir = process.cwd()
  let previous: GateReport | undefined
  function record(round: number, ids: string[], coverage: 'full' | 'preflight') {
    const report = buildGateVerdict({
      ...initial,
      actorName: '测试',
      evidenceBaseDir: dir,
      round,
      budget: { repairs: round - 1, maxRepairs: 10, explored: 0, maxExplorations: 0 },
      coverage,
      previous,
      defects: ids.map((root, i) => ({ ...issue(root), id: root + '-' + i })),
    })
    previous = report
    return report
  }
  assert.deepEqual(record(1, ['contour', 'contour', 'line'], 'full').changes.added, ['contour', 'line'])
  const dirty = record(2, ['margin', 'edge', 'line'], 'preflight')
  assert.deepEqual(dirty.changes.unverified, ['contour'])
  assert.deepEqual(dirty.changes.resolved, [])
  const retry = record(3, ['edge'], 'preflight')
  assert.deepEqual(retry.changes.unresolved, ['edge'])
  assert.deepEqual(retry.changes.resolved, ['margin'])
  assert.deepEqual(retry.changes.unverified, ['line', 'contour'])
  const visual = record(4, ['contour'], 'full')
  assert.deepEqual(visual.changes.unresolved, ['contour'])
  assert.deepEqual(visual.changes.resolved, ['edge', 'line'])
  assert.deepEqual(record(5, ['new'], 'full').changes.resolved, ['contour'])
  const again = record(6, ['contour'], 'full')
  assert.deepEqual(again.changes.regressed, ['contour'])
  assert.match(renderReviewReportHtml(again, dir), /回归 1/)
  assert.throws(() => record(7, [], 'preflight'), /审校未完成/)
  assert.equal(record(7, [], 'full').result, 'PASS')
})

test('独立复查重绑别名、回填漏报、区分新发现，对遗漏和未复查拒绝放行', () => {
  const previous = new Map(
    ['edge', 'drift', 'fixed'].map((id) => [
      id,
      { ...issue(id), source: 'prior', evidence: [{ kind: 'note' as const, text: 'old' }] },
    ]),
  )
  const current = ['alias', 'new'].map((id) => ({ ...previous.get('edge')!, rootCauseId: id, id }))
  const open = new Set(['edge', 'drift'])
  const same = { current: 'alias', origin: 'same', previous: 'edge', evidence: 'still visible' }
  const found = { current: 'new', origin: 'previously_visible', previous: null, evidence: 'also in old' }
  const omitted = { previous: 'drift', status: 'still_present', evidence: 'not in new report' }
  const doc = { completed: true, summary: 'checked', findings: [same, found], omissions: [omitted] }
  const evaluate = (extra = {}) => reconcile({ ...doc, ...extra }, previous, open, current)
  assert.deepEqual(
    evaluate().defects.map((d) => d.rootCauseId),
    ['edge', 'new', 'drift'],
  )
  assert.throws(() => evaluate({ omissions: [] }), /遗漏/)
  assert.throws(() => evaluate({ omissions: [{ ...omitted, status: 'unverified' }] }), /未能复查/)
  assert.throws(() => evaluate({ findings: [same] }), /遗漏/)
  assert.throws(() => evaluate({ findings: [same, { ...found, origin: ['previously_visible'] }] }), /新增归因/)
  assert.throws(() => evaluate({ findings: [same, same, found] }), /重复/)
  assert.throws(() => evaluate({ findings: [{ ...same, previous: 'ghost' }, found] }), /历史根因/)
  assert.equal(evaluate({ omissions: [{ ...omitted, status: 'resolved' }] }).defects.length, 2)
})

test('同一个临时根因下的原画结构与实机遮挡分别重绑，不能互相销账', () => {
  const defect = (id: string) => ({
    ...issue(id),
    evidence: [{ kind: 'note' as const, text: id }],
    source: 'test',
  })
  const previous = new Map(['structure', 'occlusion'].map((id) => [id, defect(id)]))
  const current = ['art', 'game'].map((id) => ({ ...defect(id), rootCauseId: 'iris' }))
  const findings = current.map((d, i) => ({
    current: d.id,
    origin: 'same',
    previous: i ? 'occlusion' : 'structure',
    evidence: 'matched',
  }))
  const check = (items: typeof current) =>
    reconcile(
      { completed: true, summary: 'verified', findings, omissions: [] },
      previous,
      new Set(previous.keys()),
      items,
    )
  assert.deepEqual(
    check(current).defects.map((d) => d.rootCauseId),
    ['structure', 'occlusion'],
  )
  assert.throws(() => check([current[0], current[0]]), /重复/)
})

test('版本谱系深度与返修、审美探索次数分别核算', () => {
  for (const n of [-1, 0.5, Number.MAX_SAFE_INTEGER, NaN, Infinity])
    assert.throws(() => evaluateGate({ ...initial, budget: { ...budget, maxRepairs: n } }), /maxRepairs/)
  assert.throws(() => evaluateGate({ ...initial, round: 0 }), /round/)
  const obsolete = { ...budget, usedRepairs: 1 }
  assert.throws(() => evaluateGate({ ...initial, budget: obsolete }), /未知审校预算字段 usedRepairs/)
  for (const key of ['repairs', 'explored'])
    assert.throws(() => evaluateGate({ ...initial, budget: { ...budget, [key]: 1 } }), /超出/)
  const exploration = { ...budget, explored: 1, maxExplorations: 1 }
  const report = evaluateGate({ ...initial, round: 2, budget: exploration, defects: [issue('edge')] })
  assert.deepEqual(report.budget, exploration)
  assert.equal(report.action, 'escalate_to_human')
  const repaired = evaluateGate({
    ...initial, round: 2, defects: [issue('edge')],
    budget: { repairs: 3, maxRepairs: 4, explored: 0, maxExplorations: 0 },
  })
  assert.equal(repaired.action, 'return_to_producer')
})
