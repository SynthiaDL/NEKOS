import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import { loadDesign } from './design/brief.ts'

// Delivery check for the shipped commissions. The split is outside the
// commission so it cannot enter a drawing or a reviewer's instructions.
test('凪的迭代与留出委托可直接加载，不复用动作或预先指定候选', () => {
  const dir = path.join(import.meta.dirname, 'specs/nagi')
  const names = fs.readdirSync(dir).filter((n) => n.endsWith('.json'))
  const iteration = names.filter((n) => n.startsWith('iteration-'))
  const holdout = names.filter((n) => /^holdout-\d+\.json$/.test(n))
  assert.equal(names.length, iteration.length + holdout.length)
  assert(iteration.length >= 7 && holdout.length >= 5)
  const poses = new Set<string>()
  const actions = new Set<string>()
  const control = loadDesign(path.join(dir, iteration[0]))
  for (const name of [...iteration, ...holdout]) {
    const { brief, repairs, maxJobs } = loadDesign(path.join(dir, name))
    assert.equal(brief.spec.actorId, 'nagi')
    assert.equal(brief.spec.identity, control.brief.spec.identity)
    assert.equal(brief.reference, control.brief.reference)
    assert.equal(brief.background, control.brief.background)
    assert.deepEqual(brief.spec.canvas, control.brief.spec.canvas)
    assert.deepEqual(repairs, control.repairs)
    assert.equal(maxJobs, 1)
    assert.equal(brief.candidateCount, 1)
    assert.equal(brief.spec.cells.length, 1)
    assert(brief.behaviors.every((b) => !b.candidates.length))
    const { pose } = brief.spec.cells[0]
    assert(!poses.has(pose.id) && !actions.has(pose.brief), '动作重复 ' + name)
    poses.add(pose.id)
    actions.add(pose.brief)
  }
})
