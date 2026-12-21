import { setup, approve, receipt } from './test-fixtures/workflow.ts'
import { makeRectPng } from './test-fixtures/png.ts'
import fs from 'node:fs'
import path from 'node:path'
import os from 'node:os'
import assert from 'node:assert/strict'
import test from 'node:test'
import { sameFile, writeJsonAtomic } from './shared/files.ts'
import { runArtPipeline } from './pipeline/run.ts'
import { spawnSync } from 'node:child_process'
import { loadDesign } from './design/brief.ts'
import { charge } from './agent/tasks.ts'

test('保存预约失败不消耗未发起的岗位调用', () => {
  const state = { totalModelCalls: 2, maxCalls: 3 }
  const ctx = {
    budget: state,
    save() {
      throw new Error('write failed')
    },
  }
  assert.throws(() => charge(ctx), /write failed/)
  assert.equal(state.totalModelCalls, 2)
})
test('Windows 瞬时占用保留原断点，替换重试成功且无临时文件', { skip: process.platform !== 'win32' }, (t) => {
  const { base } = setup(t)
  const file = path.join(base, 'state.json')
  writeJsonAtomic(file, { round: 1 })
  const replace = fs.renameSync
  let tries = 0
  const hook = t.mock.method(fs, 'renameSync', (src: fs.PathLike, dest: fs.PathLike) => {
    if (dest === file && ++tries <= 2) {
      assert.equal(JSON.parse(fs.readFileSync(file, 'utf8')).round, 1)
      throw Object.assign(new Error('busy'), { code: 'EPERM' })
    }
    replace(src, dest)
  })
  try {
    writeJsonAtomic(file, { round: 2 })
  } finally {
    hook.mock.restore()
  }
  assert.equal(tries, 3)
  assert.equal(JSON.parse(fs.readFileSync(file, 'utf8')).round, 2)
  assert(!fs.readdirSync(base).some((f) => f.endsWith('.tmp')))
})

test('预演不写盘，全部独立审校通过后人工签收，续跑复核设计证据且不重复调用', async (t) => {
  const { options, log, actorDir, read } = setup(t)
  const dry = await runArtPipeline({ ...options, dryRun: true })
  assert('dryRun' in dry && !fs.existsSync(actorDir))
  assert.deepEqual(log, [])
  const a = await approve(options)
  assert('status' in a && a.status === 'ready' && a.designPath && a.deliveryPath)
  assert.equal(a.kind, 'art-design')
  assert.deepEqual([...log].sort(), ['macro_pick', 'macro_read', 'micro_game', 'micro_identity', 'micro_inspect'])
  assert.equal(a.totalModelCalls, log.length)
  const resume = { ...options, resume: true }
  const b = await runArtPipeline(resume)
  assert('status' in b && b.status === 'ready')
  assert.equal(b.designPath, a.designPath)
  assert.equal(b.deliveryPath, a.deliveryPath)
  assert.equal(b.totalModelCalls, a.totalModelCalls)
  assert.equal(log.length, a.totalModelCalls)
  const state = read('art-state.json')
  fs.appendFileSync(path.join(state.designPath, 'choices.json'), ' ')
  await assert.rejects(runArtPipeline(resume), /快照/)
  assert.equal(log.length, a.totalModelCalls)
})
test('宏观退选时不签收，归并两条观察后保留两个验收条件', async (t) => {
  const { options, log, read } = setup(t, 'macro')
  const result = await runArtPipeline(options)
  assert('status' in result && result.status === 'escalated')
  const report = read('design/initial/' + result.batches[0].folder + '/evidence/initial-1/verdict/verdict.json')
  assert.equal(report.counts.defects, 1)
  assert.equal(report.dedupedDefects[0].observations.length, 2)
  assert(log.includes('micro_inspect'))
  assert.equal(result.review, undefined)
  assert.equal(result.deliveryPath, undefined)
  assert.match(JSON.stringify(report.dedupedDefects[0].evidence), /obstruction visible from both angles 2/)
})
test('实机岗的造型偏好进入报告，不消耗返修，不给生产岗派工', async (t) => {
  const { options, log, read } = setup(t)
  const state = await runArtPipeline({ ...options, repairs: { design: 2 } })
  assert('status' in state && state.status === 'awaiting_review')
  const report = read('design/initial/' + state.batches[0].folder + '/evidence/initial-1/verdict/verdict.json')
  assert.equal(report.result, 'PASS')
  assert.deepEqual(report.counts, { defects: 0, preferences: 1 })
  assert.equal(report.preferences[0].summary, 'prefer shorter tail')
  assert.equal(report.history.open.length, 0)
  assert(!log.includes('design_producer'))
})

test('续跑按每批实际采纳记录核对待修分支和用量，即使两份快照一致也拒绝矛盾记录', async (t) => {
  const { options, actorDir, log, read } = setup(t)
  const initial = await runArtPipeline({ ...options, repairs: { design: 1 } })
  assert('status' in initial && initial.status === 'awaiting_review')
  const [batch] = initial.batches
  const dir = path.join('design', batch.name, batch.folder)
  const store = (file: string, data: unknown) => {
    for (const snapshot of ['evidence', 'sealed'])
      writeJsonAtomic(path.join(actorDir, dir, snapshot, file), data)
  }
  const resume = { ...options, resume: true }
  const invalid = { ...batch, pending: [batch.winner] }
  store('batch.json', invalid)
  writeJsonAtomic(path.join(actorDir, 'art-state.json'), { ...initial, batches: [invalid] })
  await assert.rejects(runArtPipeline(resume), /未结稿件来源不符/)
  store('batch.json', batch)
  writeJsonAtomic(path.join(actorDir, 'art-state.json'), initial)
  const file = path.join(batch.versions[0].id, 'verdict', 'verdict.json')
  const report = read(path.join(dir, 'evidence', file))
  assert.equal(report.budget.repairs, 0)
  report.budget.repairs = 1
  store(file, report)
  await assert.rejects(runArtPipeline(resume), /候选裁决不符/)
  assert.equal(log.length, initial.totalModelCalls)
})

test('同一候选的两种观察范围同轮归并、共同派工，重启后保留两项要求', async (t) => {
  const { options, clearDefects, log, read } = setup(t, 'mixed')
  const x = await runArtPipeline(options)
  assert('status' in x && x.status === 'escalated')
  const report = read('design/initial/' + x.batches[0].folder + '/evidence/initial-1/verdict/verdict.json')
  assert.equal(report.counts.defects, 1)
  assert.equal(report.totalRawDefects, 2)
  assert(!log.includes('design_producer'))
  clearDefects()
  const y = await runArtPipeline({ ...options, resume: true, repairs: { design: 1 } })
  assert('status' in y && y.status === 'awaiting_review')
  for (const r of ['design_producer', 'micro_compare', 'design_group', 'production_plan', 'design_history'])
    assert.equal(log.filter((k) => k === r).length, 1)
  assert.equal(y.batches.at(-1)?.winner, 'repair-1-1')
})
test('合格后允许独立探索，平局仍保留通过的版本，换序比较两次', async (t) => {
  const { options, log, read } = setup(t)
  const y = await runArtPipeline({ ...options, repairs: { exploration: 2 } })
  assert('status' in y && y.status === 'awaiting_review')
  assert.equal(y.batches.length, 2)
  assert.equal(y.batches[1].mode, 'explore')
  assert.equal(y.batches[1].winner, 'initial-1')
  const report = read('design/explore-1/' + y.batches[1].folder + '/evidence/explore-1-1/verdict/verdict.json')
  assert.equal(report.round, 2)
  assert.deepEqual(report.budget, { repairs: 0, maxRepairs: 0, explored: 1, maxExplorations: 2 })
  assert.equal(log.filter((r) => r === 'design_choice').length, 2)
  assert.equal(log.filter((r) => r === 'design_producer').length, 1)
})
test('探索只为目标格预留一名主笔，同时保证整套复验和双序比较预算', async (t) => {
  const { options, log, request } = setup(t)
  assert(request.maxJobs > 1)
  const exploring = { ...options, repairs: { exploration: 1 } }
  const plan = await runArtPipeline({ ...exploring, dryRun: true })
  assert('dryRun' in plan)
  assert.equal(plan.explorationReserve, 1 + 1 + 7 + 2)
  const maxCalls = 5 + plan.explorationReserve
  const y = await runArtPipeline({ ...exploring, maxCalls: maxCalls - 1 })
  assert('status' in y && y.status === 'awaiting_review' && y.explorationStop)
  assert.equal(log.length, 5)
  assert.equal(y.batches.length, 1)
  const resumed = await runArtPipeline({ ...options, resume: true, maxCalls })
  assert('status' in resumed && resumed.status === 'awaiting_review')
  assert.equal(resumed.batches.length, 2)
  assert.equal(log.filter((r) => r === 'production_plan').length, 1)
})
test('定稿前增拨探索，双向稳定胜出才换推荐，旧回执不能签收新批次', async (t) => {
  const { options, log } = setup(t)
  const base = await runArtPipeline(options)
  assert('status' in base && base.status === 'awaiting_review' && base.review)
  const oldDecision = receipt(options)
  const runner = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const answer = await runner(job)
    if (job.roleName !== 'design_choice') return answer
    const first = path.basename(path.dirname(job.logDir))
    return { response: JSON.stringify({ ...JSON.parse(answer.response), choice: first === '0' ? 'B' : 'A' }) }
  }
  const resume = { ...options, resume: true }
  const explored = await runArtPipeline({ ...resume, repairs: { exploration: 1 } })
  assert('status' in explored && explored.status === 'awaiting_review' && explored.review)
  assert.equal(explored.review.recommended, 'explore-1-1')
  assert.notEqual(explored.review.ticket, base.review.ticket)
  assert.equal(explored.designPath, undefined)
  assert.equal(explored.deliveryPath, undefined)
  await assert.rejects(runArtPipeline({ ...resume, feedbackPath: oldDecision }), /过期/)
  const adopted = await runArtPipeline({ ...resume, feedbackPath: receipt(options) })
  assert('status' in adopted && adopted.designPath && adopted.status === 'ready')
  assert.equal(adopted.review?.decision?.candidate, 'explore-1-1')
  assert.equal(adopted.batches[1].winner, 'explore-1-1')
  assert(adopted.deliveryPath && fs.statSync(adopted.deliveryPath).isDirectory())
  assert.equal(log.filter((r) => r === 'production_plan').length, 1)
})
test('初审无缺陷时，探索中发现的问题仍需比较原稿，单列旧稿漏报', async (t) => {
  const { options, log, read } = setup(t)
  const render = options.deps!.views!
  let frame = 0
  const shot = (n: number) => makeRectPng(80, 120, [12, 10, 68, 104], [88, n, 80, 255]).buf
  options.deps!.views = async (args) => {
    const views = await render(args)
    const offset = ++frame * 10
    views.game.forEach((file, i) => fs.writeFileSync(file, shot(offset + i)))
    return views
  }
  const runner = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    if (job.roleName === 'design_history') {
      log.push(job.roleName)
      return {
        response: JSON.stringify({
          completed: true,
          summary: 'seen before',
          findings: [
            {
              current: 'C1',
              previous: null,
              origin: 'previously_visible',
              evidence: 'same outline in both versions',
            },
          ],
          omissions: [],
        }),
      }
    }
    const result = await runner(job)
    if (job.roleName === 'micro_game' && log.includes('design_producer')) {
      const r = JSON.parse(result.response)
      r.findings = [
        {
          cell: 'stand_blue',
          scope: 'micro',
          condition: 'desktop',
          title: 'outline',
          evidence: 'white pixels',
          requirement: 'clean silhouette',
          exclusion: 'also visible against dark wall',
          acceptance: 'clean edge',
        },
      ]
      return { response: JSON.stringify(r) }
    }
    return result
  }
  const flow = await runArtPipeline({ ...options, repairs: { exploration: 1 } })
  assert('status' in flow && flow.status === 'escalated')
  assert.equal(log.filter((s) => s === 'design_history').length, 1)
  assert.equal(flow.batches[1].winner, null)
  assert.deepEqual(flow.batches[1].pending, ['explore-1-2'])
  assert.equal(flow.designPath, undefined)
  assert.match(flow.batches[1].versions[0].reason, /漏报/)
  assert(!log.includes('design_choice'))
  const correction = read('design/explore-1/' + flow.batches[1].folder + '/evidence/explore-1-2/verdict/verdict.json')
  assert.deepEqual(correction.dedupedDefects[0].sources, ['micro_game'])
  assert.deepEqual(correction.budget, { repairs: 0, maxRepairs: 0, explored: 1, maxExplorations: 1 })
  const checked = new Set<string>()
  options.deps!.roleRunner = async (job) => {
    const role = job.roleName
    if (role === 'production_plan' || role === 'design_producer') {
      checked.add(role)
      assert.match(job.prompt!, /screens/)
      assert.equal(job.attachImages!.length, 3)
      for (const [i, n] of [10, 12].entries()) assert.deepEqual(fs.readFileSync(job.attachImages![i + 1]), shot(n))
    }
    if (role === 'design_history') {
      checked.add(role)
      assert.equal(job.attachImages!.length, 6)
      for (const [i, n] of [10, 12, 30, 32].entries()) assert.deepEqual(fs.readFileSync(job.attachImages![i + 2]), shot(n))
      return { response: JSON.stringify({
        completed: true, summary: 'clear', findings: [],
        omissions: [{ previous: 'R1', status: 'resolved', evidence: 'both screens' }],
      }) }
    }
    const result = await runner(job)
    if (role !== 'production_plan') return result
    const plan = JSON.parse(result.response)
    plan.jobs[0].roots = ['D1']
    return { response: JSON.stringify(plan) }
  }
  const fixed = await runArtPipeline({ ...options, resume: true, repairs: { design: 1 } })
  assert('status' in fixed && fixed.status === 'awaiting_review')
  assert.deepEqual(checked, new Set(['production_plan', 'design_producer', 'design_history']))
  assert.equal(fixed.batches[2].versions[0].parent, 'explore-1-2')
  assert.deepEqual(fixed.batches[2].pending, [])
  assert.deepEqual(fixed.review?.candidates, ['repair-1-1'])
})
test('已完成裁决不允许换提示词继续发布', async (t) => {
  const { options, base, log } = setup(t)
  await runArtPipeline(options)
  const n = log.length
  fs.appendFileSync(path.join(base, 'micro_game.txt'), 'Changed role')
  await assert.rejects(runArtPipeline({ ...options, resume: true }), /设计输入已变化/)
  assert.equal(log.length, n)
})
test('部分探索越权保留已通过稿，未获验收的候选不能参加比较', async (t) => {
  const { options, log, request, designSpecPath } = setup(t)
  writeJsonAtomic(designSpecPath, {
    ...request,
    explorations: [
      { cell: 'stand_blue', goal: 'soften cuffs', allowed: [{ left: 20, top: 20, width: 10, height: 10 }] },
    ],
  })
  const runner = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const result = await runner(job)
    if (job.roleName !== 'production_plan') return result
    const data = JSON.parse(result.response)
    Object.assign(data.jobs[0], { scope: 'local', regions: [{ left: 20, top: 20, width: 10, height: 10 }] })
    return { response: JSON.stringify(data) }
  }
  const state = await runArtPipeline({ ...options, repairs: { exploration: 1 } })
  assert('status' in state && state.status === 'awaiting_review')
  assert.equal(state.batches[1].winner, 'initial-1')
  assert.equal(state.batches[1].versions[0].reviewed, false)
  assert.match(state.batches[1].versions[0].reason, /保护区/)
  assert(!log.includes('design_choice'))
})
test('返修改善不确定时拒收，增拨后仍从父稿修复原问题，保留拒稿和调用记录', async (t) => {
  const { options, clearDefects, log, read } = setup(t, 'micro')
  const initial = await runArtPipeline(options)
  assert('status' in initial && initial.status === 'escalated')
  clearDefects()
  const runner = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const result = await runner(job)
    if (job.roleName !== 'micro_compare') return result
    return { response: JSON.stringify({ ...JSON.parse(result.response), decision: 'uncertain' }) }
  }
  const resume = { ...options, resume: true }
  const a = await runArtPipeline({ ...resume, repairs: { design: 1 } })
  assert('status' in a && a.status === 'escalated')
  assert.equal(a.batches[1].winner, null)
  assert.deepEqual(a.batches[1].pending, ['initial-1'])
  assert.equal(a.batches[1].versions[0].accepted, false)
  assert.equal(a.totalModelCalls, log.length)
  const rejected = 'design/repair-1/' + a.batches[1].folder + '/evidence/batch.json'
  assert.deepEqual(read(rejected), a.batches[1])
  options.deps!.roleRunner = runner
  const b = await runArtPipeline({ ...resume, repairs: { design: 2 } })
  assert('status' in b && b.status === 'awaiting_review')
  assert.equal(b.batches[2].versions[0].parent, 'initial-1')
  const report = read('design/repair-2/' + b.batches[2].folder + '/evidence/repair-2-1/verdict/verdict.json')
  assert.equal(report.round, 2)
  assert.deepEqual(report.budget, { repairs: 2, maxRepairs: 2, explored: 0, maxExplorations: 0 })
  assert.equal(log.filter((k) => k === 'design_producer').length, 2)
  assert.deepEqual(read(rejected), a.batches[1])
  assert.equal(b.totalModelCalls, log.length)
})
test('多候选均独立验收，局部错误保留修复机会，不取消其他合格稿', async (t) => {
  const { options, request, designSpecPath, log, clearDefects } = setup(t, 'micro')
  request.candidateCount = 2
  request.behaviors[0].candidates.push({ png: 'b.png', camera: 'thigh' })
  writeJsonAtomic(designSpecPath, request)
  const base = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const res = await base(job)
    if (job.roleName === 'micro_inspect') clearDefects()
    return res
  }
  const initial = await runArtPipeline(options)
  assert('status' in initial && initial.status === 'awaiting_review')
  // One planner, one worker, full review, repair comparison and both orders.
  const maxCalls = initial.totalModelCalls + 1 + 1 + 7 + 1 + 2
  const resume = { ...options, resume: true, repairs: { design: 1 } }
  const paused = await runArtPipeline({ ...resume, maxCalls: maxCalls - 1 })
  assert('status' in paused && paused.status === 'awaiting_review' && paused.explorationStop)
  assert(!log.includes('production_plan'))
  const y = await runArtPipeline({ ...resume, maxCalls })
  assert('status' in y && y.status === 'awaiting_review')
  assert.deepEqual(y.batches[0].pending, ['initial-1'])
  assert.equal(y.batches[0].winner, 'initial-2')
  assert.equal(y.batches[1].versions[0].parent, 'initial-1')
  assert.equal(log.filter((k) => k === 'design_choice').length, 2)
})
test('探索与人工返修保留未参与的待修分支，增拨后只处理仍未结的版本', async (t) => {
  const { options, request, designSpecPath, read } = setup(t)
  request.candidateCount = 2
  request.behaviors[0].candidates.push({ png: 'b.png', camera: 'thigh' })
  writeJsonAtomic(designSpecPath, request)
  const run = options.deps!.roleRunner!
  let initial = true
  let repairing = false
  options.deps!.roleRunner = async (job) => {
    const result = await run(job)
    if (initial && job.roleName === 'micro_inspect') {
      initial = false
      const review = JSON.parse(result.response)
      review.findings = [{
        cell: 'stand_blue', scope: 'micro', condition: 'original', title: 'outline',
        evidence: 'gap', requirement: 'closed outline', exclusion: 'visible break', acceptance: 'no gap',
      }]
      return { response: JSON.stringify(review) }
    }
    if (repairing && job.roleName === 'production_plan') {
      const plan = JSON.parse(result.response)
      plan.jobs[0].roots = ['D1']
      return { response: JSON.stringify(plan) }
    }
    return result
  }
  const explored = await runArtPipeline({ ...options, repairs: { exploration: 1 } })
  assert('status' in explored && explored.status === 'awaiting_review')
  assert.deepEqual(explored.batches.map((b) => b.pending), [['initial-1'], ['initial-1']])
  const resume = { ...options, resume: true }
  const feedbackPath = receipt(options, 'repair', 'initial-2', [{ cell: 'stand_blue', goal: 'adjust cuffs', allowed: [] }])
  const revised = await runArtPipeline({ ...resume, feedbackPath, repairs: { design: 1 } })
  assert('status' in revised && revised.status === 'awaiting_review')
  assert.equal(revised.batches[2].versions[0].parent, 'initial-2')
  assert.deepEqual(revised.batches[2].pending, ['initial-1'])
  repairing = true
  const completed = await runArtPipeline({ ...resume, repairs: { design: 2 } })
  assert('status' in completed && completed.status === 'awaiting_review')
  const repaired = completed.batches[3]
  assert.deepEqual(repaired.versions.map((v) => v.parent), ['initial-1'])
  assert.deepEqual(repaired.pending, [])
  const report = read('design/repair-2/' + repaired.folder + '/evidence/repair-2-1/verdict/verdict.json')
  assert.equal(report.round, 2)
  assert.deepEqual(report.budget, { repairs: 2, maxRepairs: 2, explored: 1, maxExplorations: 1 })
  const again = await runArtPipeline({ ...resume, repairs: { design: 3 } })
  assert('status' in again && again.status === 'awaiting_review')
  assert.equal(again.batches.length, 4)
  assert.equal(again.totalModelCalls, completed.totalModelCalls)
})
test('调用上限跨续跑累计，复用已完成审校，拒绝覆盖任务及修改输入', async (t) => {
  const { options, log, base } = setup(t)
  const x = await runArtPipeline({ ...options, maxCalls: 1 })
  assert('status' in x && x.status === 'budget')
  assert.equal(log.length, 1)
  await assert.rejects(runArtPipeline(options), /已有设计记录/)
  const resume = { ...options, resume: true }
  const y = await runArtPipeline(resume)
  assert('status' in y && y.status === 'budget')
  assert.equal(log.length, 1)
  const done = await runArtPipeline({ ...resume, maxCalls: 12 })
  assert('status' in done && done.status === 'awaiting_review')
  assert.equal(done.totalModelCalls, log.length)
  assert.equal(log.length, 5)
  await assert.rejects(runArtPipeline({ ...resume, maxCalls: 4 }), /预算|已用岗位数/)
  fs.copyFileSync(path.join(base, 'b.png'), path.join(base, 'a.png'))
  await assert.rejects(runArtPipeline({ ...options, resume: true }), /已变化/)
  assert.equal(log.length, 5)
})
test('取消在途审校后停止派工，续跑补足中断的岗位，复用已完成的回执', async (t) => {
  const { options, log, read } = setup(t)
  const controller = new AbortController()
  const run = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const result = await run(job)
    if (log.length === 2) {
      assert.equal(job.signal, controller.signal)
      controller.abort(new Error('用户取消'))
      job.signal!.throwIfAborted()
    }
    return result
  }
  const cancelled = await runArtPipeline({ ...options, concurrency: 1, signal: controller.signal })
  assert('status' in cancelled && cancelled.status === 'cancelled')
  assert.equal(cancelled.totalModelCalls, 2)
  assert.equal(log.length, 2)
  assert.equal(read('art-state.json').status, 'cancelled')
  assert.equal(cancelled.review, undefined)
  const [finished, interrupted] = log
  options.deps!.roleRunner = run
  const done = await runArtPipeline({ ...options, resume: true })
  assert('status' in done && done.status === 'awaiting_review')
  assert.equal(log.filter((role) => role === finished).length, 1)
  assert.equal(log.filter((role) => role === interrupted).length, 2)
  assert.equal(done.totalModelCalls, log.length)
  assert.equal(log.length, 6)
})
test('并发审校失败仍保存同轮成功回执，续跑只补缺失的岗位', async (t) => {
  const { options, log, read } = setup(t)
  const run = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const result = await run(job)
    if (job.roleName === 'micro_inspect') throw new Error('interrupted')
    return result
  }
  await assert.rejects(runArtPipeline({ ...options, concurrency: 3 }), /interrupted/)
  const state = read('art-state.json')
  assert.equal(state.status, 'error')
  assert.equal(state.totalModelCalls, log.length)
  assert.deepEqual([...log].sort(), ['micro_game', 'micro_identity', 'micro_inspect'])
  options.deps!.roleRunner = run
  const done = await runArtPipeline({ ...options, resume: true })
  assert('status' in done && done.status === 'awaiting_review')
  assert.equal(done.totalModelCalls, log.length)
  assert.deepEqual([...log].sort(), [
    'macro_pick', 'macro_read', 'micro_game', 'micro_identity', 'micro_inspect', 'micro_inspect',
  ])
})
test('预约写入断点失败，未派发岗位不扣费，原预算足以续跑到人工定稿', async (t) => {
  const { options, actorDir, log, read } = setup(t)
  const checkpoint = path.join(actorDir, 'art-state.json')
  const rename = fs.renameSync
  const hook = t.mock.method(fs, 'renameSync', (src: fs.PathLike, dest: fs.PathLike) => {
    if (dest === checkpoint && JSON.parse(fs.readFileSync(src, 'utf8')).totalModelCalls === 2)
      throw new Error('reservation failed')
    rename(src, dest)
  })
  try {
    await assert.rejects(runArtPipeline({ ...options, concurrency: 1, maxCalls: 5 }), /reservation failed/)
  } finally {
    hook.mock.restore()
  }
  assert.equal(log.length, 1)
  assert.equal(read('art-state.json').totalModelCalls, 1)
  const resumed = await runArtPipeline({ ...options, resume: true })
  assert('status' in resumed && resumed.status === 'awaiting_review')
  assert.equal(resumed.maxCalls, 5)
  assert.equal(resumed.totalModelCalls, log.length)
  assert.equal(log.length, 5)
})
test('委托覆盖、禁用组合、镜头和路径由宿主严格校验', (t) => {
  const { designSpecPath, request } = setup(t)
  for (const behavior of [
    { cells: ['other'] },
    { cameras: ['unknown'] },
    { candidates: [{ png: '../a.png', camera: 'thigh' }] },
  ]) {
    writeJsonAtomic(designSpecPath, { ...request, behaviors: [{ ...request.behaviors[0], ...behavior }] })
    assert.throws(() => loadDesign(designSpecPath), /禁用|未知|越界/)
  }
})

test('CLI 预演设计委托和预算，拒绝未知入口且不创建制作目录', (t) => {
  const { options, actorDir, designSpecPath, base } = setup(t)
  const launch = (...args: string[]) =>
    spawnSync(
      process.execPath,
      [
        path.join(import.meta.dirname, 'run-pipeline.ts'),
        '--actor-dir',
        actorDir,
        '--config',
        options.configPath!,
        ...args,
      ],
      {
        encoding: 'utf8',
        windowsHide: true,
        env: { ...process.env, CODEX_BIN: path.join(base, 'missing-codex') },
      },
    )
  const help = launch('--help')
  assert.equal(help.status, 0)
  assert.match(help.stdout, /--design-spec/)
  for (const old of ['--through', '--asset-repairs', '--actor-spec']) {
    assert(!help.stdout.includes(old))
    const bad = launch('--design-spec', designSpecPath, old, '--dry-run')
    assert.notEqual(bad.status, 0)
    assert.match(bad.stderr, /ERR_PARSE_ARGS_UNKNOWN_OPTION/)
    assert.equal(bad.stdout, '')
  }
  assert.match(launch('--dry-run').stderr, /设计委托/)
  const preview = launch(
    '--design-spec',
    designSpecPath,
    '--design-repairs',
    '2',
    '--explorations',
    '3',
    '--dry-run',
  )
  assert.equal(preview.status, 0, preview.stderr)
  const plan = JSON.parse(preview.stdout)
  assert.deepEqual(plan.limits, { design: 2, exploration: 3 })
  assert(plan.explorationReserve > 0)
  assert.deepEqual(plan.cells, ['stand_blue'])
  for (const n of ['-1', '0.1', '999999999999999999999']) {
    assert.notEqual(launch('--design-spec', designSpecPath, '--design-repairs=' + n, '--dry-run').status, 0)
  }
  const defaultPlan = launch('--design-spec', designSpecPath, '--dry-run')
  assert.deepEqual(JSON.parse(defaultPlan.stdout).limits, { design: 0, exploration: 0 })
  assert(!fs.existsSync(actorDir))
})
test('缺少断点的非空目录既不能续跑也不能被新委托覆盖', async (t) => {
  const { actorDir, options, log } = setup(t)
  fs.mkdirSync(actorDir)
  const file = path.join(actorDir, 'notes.txt')
  fs.writeFileSync(file, 'keep')
  await assert.rejects(runArtPipeline({ ...options, resume: true }), /缺少设计断点/)
  await assert.rejects(runArtPipeline(options), /新设计任务需要空目录/)
  assert.deepEqual(fs.readdirSync(actorDir), ['notes.txt'])
  assert.equal(fs.readFileSync(file, 'utf8'), 'keep')
  assert.deepEqual(log, [])
})

test('分块比较覆盖最后一个字节', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-file-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  const a = path.join(dir, 'a.bin')
  const b = path.join(dir, 'b.bin')
  const bytes = Buffer.alloc(1024 * 1024 + 1, 22)
  fs.writeFileSync(a, bytes)
  fs.writeFileSync(b, bytes)
  assert(sameFile(a, b))
  bytes[bytes.length - 1] = 0
  fs.writeFileSync(b, bytes)
  assert(!sameFile(a, b))
})

test('已有定稿不能继承旧流程断点，拒绝缺失签收和伪造交付路径', async (t) => {
  const { options, actorDir, read, log } = setup(t)
  const done = await approve(options)
  assert('status' in done && done.status === 'ready' && done.deliveryPath)
  const checkpoint = path.join(actorDir, 'art-state.json')
  const data = read('art-state.json')
  const resume = { ...options, resume: true }
  const { review, designPath, deliveryPath, ...rest } = data
  assert(review && designPath && deliveryPath && !Object.hasOwn(rest, 'reopenedFrom'))
  writeJsonAtomic(checkpoint, { ...rest, status: 'running', reopenedFrom: review })
  await assert.rejects(runArtPipeline(resume), /设计断点无效/)
  writeJsonAtomic(checkpoint, { ...data, review: undefined })
  await assert.rejects(runArtPipeline(resume), /人工定稿/)
  writeJsonAtomic(checkpoint, { ...data, deliveryPath: path.join(actorDir, 'fake') })
  await assert.rejects(runArtPipeline(resume), /交付/)
  writeJsonAtomic(checkpoint, { ...data, kind: 'static-art' })
  await assert.rejects(runArtPipeline(resume), /设计断点无效/)
  assert.equal(log.length, done.totalModelCalls)
})

test('委托只接受设计返修和探索额度，预演不写任务目录', async (t) => {
  const { options, request, designSpecPath, actorDir } = setup(t)
  assert(!Object.hasOwn(request.repairs, 'asset'))
  writeJsonAtomic(designSpecPath, { ...request, repairs: { ...request.repairs, asset: 1 } })
  await assert.rejects(runArtPipeline({ ...options, dryRun: true }), /设计输入/)
  writeJsonAtomic(designSpecPath, request)
  const plan = await runArtPipeline({ ...options, dryRun: true })
  assert('dryRun' in plan)
  assert.deepEqual(plan.limits, request.repairs)
  assert(!fs.existsSync(actorDir))
})
