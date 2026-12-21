import assert from 'node:assert/strict'
import test from 'node:test'
import { runArtPipeline } from './pipeline/run.ts'
import { receipt, setup } from './test-fixtures/workflow.ts'

test('审校岗未完成时不发定稿页，续跑必须补审且不复用未完成答复', async (t) => {
  const { options, log, read } = setup(t)
  const runner = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const result = await runner(job)
    if (job.roleName !== 'macro_read') return result
    return { response: JSON.stringify({ ...JSON.parse(result.response), completed: false }) }
  }
  await assert.rejects(runArtPipeline(options), /动作盲读未完成/)
  const stopped = read('art-state.json')
  assert.equal(stopped.status, 'error')
  assert.equal(stopped.review, undefined)
  assert(!log.includes('macro_pick'))
  options.deps!.roleRunner = runner
  const resumed = await runArtPipeline({ ...options, resume: true })
  assert('status' in resumed && resumed.status === 'awaiting_review')
  assert.equal(log.filter((role) => role === 'macro_read').length, 2)
  assert.equal(resumed.totalModelCalls, 6)
})

test('人工返修无法在授权内派工时保留原稿并重新请求定稿，续跑不重复扣费', async (t) => {
  const { options, log, read } = setup(t)
  const first = await runArtPipeline(options)
  assert('status' in first && first.status === 'awaiting_review' && first.review)
  const feedbackPath = receipt(options, 'repair', undefined, [{
    cell: 'stand_blue',
    goal: 'adjust the whole sleeve',
    allowed: [{ left: 20, top: 20, width: 1, height: 1 }],
  }])
  const resume = { ...options, resume: true, repairs: { design: 2 } }
  const start = log.length
  const refusal = { completed: false, jobs: [] }
  options.deps!.roleRunner = async (job) => {
    log.push(job.roleName)
    assert.equal(job.roleName, 'production_plan')
    return { response: JSON.stringify(refusal) }
  }
  const next = await runArtPipeline({ ...resume, feedbackPath })
  assert('status' in next && next.status === 'awaiting_review' && next.review)
  assert.notEqual(next.review.ticket, first.review.ticket)
  assert.deepEqual(next.review.candidates, first.review.candidates)
  assert.equal(next.review.recommended, first.review.recommended)
  const batch = next.batches[1]
  const rejected = batch.versions[0]
  assert(!rejected.accepted && !rejected.passed && !rejected.reviewed)
  assert.match(rejected.reason, /无法派工/)
  const proof = `design/${batch.name}/${batch.folder}/evidence/receipts/candidates/${rejected.id}/planner/receipt.json`
  assert.deepEqual(read(proof).reply, refusal)
  assert.equal(next.totalModelCalls, first.totalModelCalls + 1)
  await assert.rejects(runArtPipeline({ ...resume, feedbackPath }), /过期/)
  const restored = await runArtPipeline(resume)
  assert('status' in restored && restored.status === 'awaiting_review')
  assert.deepEqual(restored.review, next.review)
  const approved = await runArtPipeline({ ...resume, feedbackPath: receipt(options) })
  assert('status' in approved && approved.status === 'ready')
  assert.equal(approved.review?.decision?.candidate, first.review.recommended)
  assert.deepEqual(log.slice(start), ['production_plan'])
})

test('自动返修未能派工时保留未结问题，续跑可提交有效规划', async (t) => {
  const { options, clearDefects } = setup(t, 'micro')
  const first = await runArtPipeline(options)
  assert('status' in first && first.status === 'escalated')
  clearDefects()
  const resume = { ...options, resume: true, repairs: { design: 1 } }
  const runner = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    assert.equal(job.roleName, 'production_plan')
    return { response: JSON.stringify({ completed: false, jobs: [] }) }
  }
  await assert.rejects(runArtPipeline(resume), /生产规划未完成/)
  options.deps!.roleRunner = runner
  const repaired = await runArtPipeline(resume)
  assert('status' in repaired && repaired.status === 'awaiting_review')
  assert.equal(repaired.batches[1].versions[0].parent, 'initial-1')
  assert.equal(repaired.batches[1].winner, 'repair-1-1')
})
