import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import { runArtPipeline } from './pipeline/run.ts'
import { makeRectPng } from './test-fixtures/png.ts'
import { setup } from './test-fixtures/workflow.ts'

test('不可配准的返修稿拒收，续跑仍针对父稿未结项另做新候选', async (t) => {
  const { options, clearDefects, log } = setup(t, 'micro')
  const initial = await runArtPipeline(options)
  assert('status' in initial && initial.status === 'escalated')
  clearDefects()
  const runner = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const reply = await runner(job)
    if (job.roleName === 'design_producer') {
      const { submission } = JSON.parse(reply.response)
      fs.writeFileSync(path.join(job.logDir, submission, 'candidate.png'), makeRectPng(80, 120, [0, 8, 50, 110]).buf)
    }
    return reply
  }
  const first = await runArtPipeline({ ...options, resume: true, repairs: { design: 1 } })
  assert('status' in first && first.status === 'escalated')
  const rejected = first.batches[1].versions[0]
  assert(!rejected.reviewed && !rejected.accepted && !rejected.passed)
  assert.match(rejected.reason, /候选无法配准 stand_blue .*触边/)
  assert.deepEqual(first.batches[1].pending, ['initial-1'])
  assert.equal(log.filter((r) => r === 'micro_inspect').length, 1)
  assert(!log.includes('design_history'))
  options.deps!.roleRunner = runner
  const second = await runArtPipeline({ ...options, resume: true, repairs: { design: 2 } })
  assert('status' in second && second.status === 'awaiting_review')
  assert.equal(second.batches[2].winner, 'repair-2-1')
  assert.equal(second.batches[2].versions[0].parent, 'initial-1')
  assert.equal(log.filter((r) => r === 'design_producer').length, 2)
  assert.equal(log.filter((r) => r === 'design_history').length, 1)
})
