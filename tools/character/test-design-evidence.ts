import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import { runArtPipeline } from './pipeline/run.ts'
import { designEvidence, requiresScreens } from './design/evidence.ts'
import { setup } from './test-fixtures/workflow.ts'
import { makeRectPng } from './test-fixtures/png.ts'

test('拒稿退步只反馈给同一父稿的制作，不增设缺陷，不污染独立审校或后续择优', async (t) => {
  const { options, clearDefects } = setup(t, 'micro')
  const first = await runArtPipeline(options)
  assert('status' in first && first.status === 'escalated')
  clearDefects()
  const run = options.deps!.roleRunner!
  const resume = (design: number) => runArtPipeline({ ...options, resume: true, repairs: { design } })
  let retry = false
  const seen = new Set<string>()
  options.deps!.roleRunner = async (job) => {
    const production = job.roleName === 'production_plan' || job.roleName === 'design_producer'
    if (production && retry) {
      assert.match(job.prompt!, /rejected expression/)
      assert.doesNotMatch(job.prompt!, /private comparison/)
      seen.add(job.roleName)
    } else assert.doesNotMatch(job.prompt!, /rejected expression/)
    const result = await run(job)
    if (!retry && job.roleName === 'micro_compare')
      return { response: JSON.stringify({
        completed: true, decision: 'regressed', evidence: 'private comparison',
        regressions: [{ evidence: 'rejected expression', requirement: 'readable', exclusion: 'same scale' }],
      }) }
    return result
  }
  const failed = await resume(1)
  assert('status' in failed && failed.status === 'escalated')
  assert.deepEqual(failed.batches[1].pending, ['initial-1'])
  retry = true
  const recovered = await resume(2)
  assert('status' in recovered && recovered.status === 'awaiting_review')
  assert.deepEqual(seen, new Set(['production_plan', 'design_producer']))
})

test('同格实机观察随归并和已修复要求保留，纯原画只按原稿对照', (t) => {
  const { base } = setup(t)
  const root = {
    rootCauseId: 'a',
    checks: [{
      trigger: 'sample',
      title: 'micro_game',
      acceptance: 'micro_game',
      notes: [],
      observations: [{ round: 1, id: 'one', source: 'micro_inspect' }],
    }],
  }
  assert(!requiresScreens({ open: [root], preserve: [] }, 'sample'))
  root.checks[0].observations.push({ round: 2, id: 'two', source: 'micro_game' })
  assert(requiresScreens({ open: [], preserve: [root] }, 'sample'))
  assert(!requiresScreens({ open: [root], preserve: [] }, 'another'))
  const dirs: [string, string, string] = [base, base, base]
  fs.mkdirSync(path.join(base, 'originals'))
  fs.copyFileSync(path.join(base, 'a.png'), path.join(base, 'originals/sample.png'))
  assert.deepEqual(designEvidence(dirs, 'sample', false).slots, [1, 1, 1])
  assert.throws(() => designEvidence(dirs, 'sample', true), /实机复核|不存在/)
})

test('双端遮挡从原稿进入派工和工作室，复核和择优附上同格短对白前后证据', async (t) => {
  const { options, log, clearDefects } = setup(t, 'macro')
  const run = options.deps!.roleRunner!
  const render = options.deps!.views!
  const shot = (n: number) => makeRectPng(80, 120, [12, 10, 68, 104], [88, n, 80, 255]).buf
  let frame = 0
  options.deps!.views = async (args) => {
    const r = await render(args)
    const offset = ++frame * 10
    r.game.forEach((f, i) => fs.writeFileSync(f, shot(offset + i)))
    return r
  }
  const checked = new Set<string>()
  options.deps!.roleRunner = async (job) => {
    const role = job.roleName
    const files = job.attachImages!
    if (role === 'production_plan' || role === 'design_producer') {
      checked.add(role)
      // The previous drawing and identity reference are identical in this fixture.
      assert.equal(files.length, 3)
      for (const [i, n] of [10, 12].entries()) assert.deepEqual(fs.readFileSync(files[1 + i]), shot(n))
      assert.match(job.prompt!, /screens/)
    }
    if (role === 'design_history' || role === 'micro_compare') {
      checked.add(role)
      const views = JSON.parse(job.prompt!.split('\n').find(s => s.startsWith('VIEWS='))!.slice(6))
      assert.equal(files.length, 6)
      assert.deepEqual(views.screens, {
        first: { desktopShort: 3, mobileShort: 4 },
        last: { desktopShort: 3, mobileShort: 4 },
        current: { desktopShort: 5, mobileShort: 6 },
      })
      for (const [i, n] of [10, 12, 20, 22].entries()) assert.deepEqual(fs.readFileSync(files[2 + i]), shot(n))
      if (role === 'design_history') return { response: JSON.stringify({
        completed: true, summary: 'verified', findings: [],
        omissions: [{ previous: 'R1', status: 'resolved', evidence: 'both screens' }],
      }) }
    }
    return run(job)
  }
  const first = await runArtPipeline(options)
  assert('status' in first && first.status === 'escalated')
  assert(!log.includes('design_producer'))
  clearDefects()
  const next = await runArtPipeline({ ...options, resume: true, repairs: { design: 1 } })
  assert('status' in next && next.status === 'awaiting_review')
  assert.deepEqual(checked, new Set(['production_plan', 'design_producer', 'design_history', 'micro_compare']))
})
