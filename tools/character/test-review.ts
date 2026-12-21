import test, { type TestContext } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import os from 'node:os'
import { buildGateVerdict, readGateReport, writeVerdictFiles } from './review/verdict.ts'
import { renderReviewReportHtml, renderEscalation } from './human/report.ts'
import { runProcess } from './shared/process.ts'
import { makeRectPng } from './test-fixtures/png.ts'
import { resolveSafeRelativePath } from './contracts/manifest-boundary.ts'

const budget = { repairs: 0, maxRepairs: 2, explored: 0, maxExplorations: 1 }
const initial = {
  gate: 'Art Design', actorName: '测试角色', budget, round: 1, previous: undefined,
  coverage: 'full', preferences: [], defects: [],
} as const

test('设计图路径须在委托目录内，扩展名、文件存在性和目录链接均须核验', (t) => {
  const dir = fixture(t)
  const root = path.join(dir, 'brief')
  const other = path.join(dir, 'other')
  fs.mkdirSync(root)
  fs.mkdirSync(other)
  const image = makeRectPng(16, 16, [2, 2, 14, 14]).buf
  fs.writeFileSync(path.join(other, 'outside.png'), image)
  fs.writeFileSync(path.join(root, 'ref.png'), image)
  const resolve = (name: string) => resolveSafeRelativePath(root, name, '参考图', { allowedExtensions: ['.png'] })
  assert.equal(resolve('ref.png').absolute, path.join(root, 'ref.png'))
  assert.throws(() => resolve('../other/outside.png'), /越界路径段/)
  assert.throws(() => resolve(path.join(other, 'outside.png')), /相对 POSIX 路径/)
  assert.throws(() => resolve('ref.jpg'), /扩展名/)
  assert.throws(() => resolve('missing.png'), /文件不存在/)
  fs.symlinkSync(other, path.join(root, 'link'), process.platform === 'win32' ? 'junction' : 'dir')
  assert.throws(() => resolve('link/outside.png'), /真实路径逃逸/)
})

test('报告按根因汇总并保留证据，缺失证据时拒绝签收，超限升级', (t) => {
  const dir = fixture(t)

  const shot = path.join(dir, 'ev.png')
  fs.writeFileSync(shot, makeRectPng(16, 16, [2, 2, 14, 14]).buf)

  const base = { ...initial, evidenceBaseDir: dir }
  const defect = {
    id: 'r1', domain: '取景与画布', rootCauseId: 'registration',
    title: '抱胸袖口偏位', trigger: 'fold_blue', acceptance: '保持腕部与袖口接合',
    evidence: [{ kind: 'image' as const, path: 'ev.png', caption: '原画' }],
    reproduced: true, source: 'role1',
  }
  const failed = buildGateVerdict({
    ...base,
    defects: [
      defect,
      {
        ...defect, id: 'r2', source: 'role2', title: '腕部遮挡错误', trigger: 'fold_blue',
        evidence: [{ kind: 'note', text: '手腕与袖口之间露出底色' }], acceptance: '手腕与袖口接合处不露底',
      },
      { ...defect, id: 'r3', source: 'role3', rootCauseId: 'unverified_ghost', reproduced: false },
    ],
  })
  assert.equal(failed.passed, false)
  assert.equal(failed.action, 'return_to_producer')
  assert.equal(failed.counts.defects, 1)
  assert.equal(failed.dedupedDefects.length, 1)
  assert.equal(failed.unreproducedDropped.length, 1)

  const escalated = buildGateVerdict({
    ...base, round: 2, previous: failed, budget: { ...budget, repairs: 2, explored: 1 }, defects: [defect],
  })
  assert.equal(escalated.passed, false)
  assert.equal(escalated.action, 'escalate_to_human')

  const broken = { ...defect, evidence: [{ kind: 'image' as const, path: 'missing.png' }] }
  assert.throws(() => buildGateVerdict({ ...base, round: 1, defects: [broken] }), /失效证据链接/)

  const subReportDir = path.join(dir, 'report-out')
  fs.mkdirSync(subReportDir, { recursive: true })

  const passed = buildGateVerdict({
    ...base,
    preferences: [{ id: 'a1', domain: '配色', summary: '偏好低饱和配色', reason: '请人类选择色调' }],
  })
  assert.equal(passed.passed, true)
  assert.equal(passed.action, 'pass')
  const html = renderReviewReportHtml(passed, subReportDir)
  assert.match(html, /放行/)
  assert.match(renderReviewReportHtml(failed, subReportDir), /\.\.\/ev\.png/)
  assert.match(html, /偏好低饱和配色/)
  assert.match(html, /第 1 轮 · 返修 0\/2 次 · 探索 0\/1 次/)
  const escMd = renderEscalation(escalated)
  assert.match(escMd, /第 2 轮 · 返修 2\/2 次 · 探索 1\/1 次/)
  assert.match(escMd, /超限升级/)
  assert.match(escMd, /抱胸袖口偏位/)
  assert.equal(failed.dedupedDefects[0].evidence.length, 2)
})

test('流水线裁决文件按轮回读，重新发布通过报告时移除过期摘要', (t) => {
  const dir = fixture(t)
  const pass = buildGateVerdict({ ...initial, evidenceBaseDir: dir })
  const out = path.join(dir, 'review')
  const first = writeVerdictFiles(out, pass)
  assert(fs.existsSync(first.htmlPath))
  assert.deepEqual(readGateReport(first.verdictPath, undefined), pass)
  const next = {
    ...initial, evidenceBaseDir: dir, round: 2, previous: pass,
    budget: { ...budget, repairs: 2, explored: 1 },
  }
  const fail = buildGateVerdict({ ...next, defects: [{
    id: 'h1', domain: '取景与画布', rootCauseId: 'h1', title: '缺陷测试', trigger: 'fold_white',
    evidence: [{ kind: 'note', text: '边缘' }], acceptance: '清零', reproduced: true, source: 'micro_game',
  }] })
  const second = writeVerdictFiles(out, fail)
  assert.match(fs.readFileSync(second.escPath, 'utf8'), /超限升级/)
  assert.deepEqual(readGateReport(second.verdictPath, pass), fail)
  assert.throws(() => readGateReport(second.verdictPath, undefined), /前轮裁决/)
  writeVerdictFiles(out, pass)
  assert(!fs.existsSync(second.escPath))
  assert.deepEqual(readGateReport(second.verdictPath, undefined), pass)
})

function fixture(t: TestContext) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-review-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 }))
  return dir
}

test('只接受完整裁决，拒绝裸数组、部分观察、遗失凭据或伪造的汇总与历史', (t) => {
  const dir = fixture(t)
  const file = path.join(dir, 'verdict.json')
  const report = buildGateVerdict({ ...initial, evidenceBaseDir: dir })
  const invalid = (value: unknown, message: RegExp) => {
    fs.writeFileSync(file, JSON.stringify(value))
    assert.throws(() => readGateReport(file, undefined), message)
  }
  invalid([], /裁决记录无效/)
  invalid({ completed: true, defects: [] }, /裁决记录无效/)
  invalid({ ...report, completed: false }, /裁决与观察/)
  invalid({ ...report, coverage: 'preflight' }, /审校未完成/)
  invalid({ ...report, passed: false }, /裁决与观察/)
  invalid({ ...report, counts: { ...report.counts, defects: 1 } }, /裁决与观察/)
  invalid({ ...report, history: { ...report.history, open: ['never-seen'] } }, /裁决与观察/)
  for (const [key, message] of [
    ['coverage', /裁决记录无效/], ['budget', /缺少审校预算/], ['preferences', /preferences/],
    ['history', /裁决与观察/], ['round', /round/],
  ] as const) {
    const partial = { ...report }
    assert(Object.hasOwn(partial, key))
    Reflect.deleteProperty(partial, key)
    invalid(partial, message)
  }
})

test('审校子进程启动错误不重复关闭描述符，超时和取消均收回进程', async (t) => {
  const dir = fixture(t)
  const options = {
    cwd: dir,
    eventsFile: path.join(dir, 'events.jsonl'),
    stderrFile: path.join(dir, 'stderr.log'),
    command: process.execPath,
    args: ['-e', 'setTimeout(()=>{},30000)'],
    stdinText: 'test',
    timeoutSec: 1,
  }
  await assert.rejects(runProcess({ ...options, command: path.join(dir, 'missing-program') }), { code: 'ENOENT' })
  const cancel = new AbortController()
  const pending = runProcess({ ...options, signal: cancel.signal })
  cancel.abort()
  await assert.rejects(pending, /已取消/)
  await assert.rejects(runProcess(options), /子进程超时/)
  assert.equal((await runProcess({ ...options, args: ['-e', 'process.exit(0)'], timeoutSec: 10 })).code, 0)
})
