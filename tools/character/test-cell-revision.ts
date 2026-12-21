import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import type { AgentContext } from './agent/tasks.ts'
import { validatePipelineConfig } from './config.ts'
import { loadDesign } from './design/brief.ts'
import { produceRevision } from './design/revision.ts'
import { decodePng, encodePng } from './image/png.ts'
import { runArtPipeline } from './pipeline/run.ts'
import { readJson, writeJsonAtomic } from './shared/files.ts'
import { matrixFixture } from './test-fixtures/matrix.ts'
import { setup } from './test-fixtures/workflow.ts'

const regions = [20, 48].map((left) => ({ left, top: 30, width: 4, height: 6 }))

test('把同格两个根因拆成不相交任务时，整份计划在绘画前被拒，只计入规划调用', async (t) => {
  const { options, log, read } = setup(t, 'micro')
  const runner = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const result = await runner(job)
    if (job.roleName !== 'design_group') return result
    return { response: JSON.stringify({ clusters: [1, 2].map((n) => ({ members: [n], reason: null })) }) }
  }
  const initial = await runArtPipeline(options)
  assert('status' in initial && initial.status === 'escalated')
  const start = log.length
  options.deps!.roleRunner = async (job) => {
    log.push(job.roleName)
    assert.equal(job.roleName, 'production_plan')
    assert.match(job.prompt, /"roots":\["D1","D2"\]/)
    const jobs = regions.map((region, i) => ({
      cell: 'stand_blue', scope: 'local', regions: [region], roots: ['D' + (i + 1)], goal: 'fix ' + i,
    }))
    return { response: JSON.stringify({ completed: true, jobs }) }
  }
  await assert.rejects(
    runArtPipeline({ ...options, resume: true, repairs: { design: 1 } }),
    /重复派工 stand_blue/,
  )
  const state = read('art-state.json')
  assert.deepEqual(log.slice(start), ['production_plan'])
  assert.equal(state.totalModelCalls, initial.totalModelCalls + 1)
  assert.deepEqual(state.batches, initial.batches)
})

test('同轮跨格并行，每格一人收到该格全部目标和保护项，多区域修改保留对应母版且续跑不重派', async (t) => {
  const { options, base, request, designSpecPath, log } = setup(t)
  const [stand, wave] = ['stand_blue', 'wave_blue']
  writeJsonAtomic(designSpecPath, {
    ...request,
    matrix: matrixFixture(),
    behaviors: [{ ...request.behaviors[0], cells: [stand, wave], candidates: [] }],
  })
  const plan = loadDesign(designSpecPath)
  const source = path.join(base, 'prior')
  const work = path.join(base, 'work')
  const originals = new Map([
    [stand, fs.readFileSync(path.join(base, 'a.png'))],
    [wave, fs.readFileSync(path.join(base, 'b.png'))],
  ])
  fs.mkdirSync(path.join(source, 'originals'), { recursive: true })
  for (const [cell, bytes] of originals) fs.writeFileSync(path.join(source, 'originals', cell + '.png'), bytes)
  const choices = [stand, wave].map((cell) => ({ cell, camera: 'thigh', preserve: ['pose'] }))
  writeJsonAtomic(path.join(source, 'choices.json'), choices)
  fs.writeFileSync(path.join(source, 'standard.md'), 'fixture')
  const requirement = (trigger: string, title: string) => ({
    rootCauseId: title,
    checks: [{
      trigger, title, acceptance: 'check ' + title, notes: [],
      observations: [{ round: 1, id: title, source: 'micro_inspect' }],
    }],
  })
  const goals = {
    open: [requirement(stand, 'left-cuff'), requirement(stand, 'right-cuff'), requirement(wave, 'palm')],
    preserve: [requirement(stand, 'neckline'), requirement(wave, 'elbow')],
  }
  // Reverse the planner's order to exercise cell identity independently of list position.
  const jobs = [
    { cell: wave, scope: 'local', goal: 'wave fix', regions: [regions[0]], roots: ['D1'] },
    { cell: stand, scope: 'local', goal: 'stand fix', regions, roots: ['D1', 'D2'] },
  ]
  const edited = new Map<string, Buffer>()
  const runner = options.deps!.roleRunner!
  let release!: () => void
  const bothStarted = new Promise<void>((resolve) => { release = resolve })
  const ctx: AgentContext = {
    config: validatePipelineConfig(readJson(options.configPath!), base),
    budget: { totalModelCalls: 0, maxCalls: 3 },
    emit() {}, save() {},
    async roleRunner(job) {
      const reply = await runner(job)
      if (job.roleName === 'production_plan') return { response: JSON.stringify({ completed: true, jobs }) }
      assert.equal(job.roleName, 'design_producer')
      if (log.filter((role) => role === 'design_producer').length === 2) release()
      await bothStarted
      const cell = path.basename(path.dirname(job.logDir))
      const task = jobs.find((item) => item.cell === cell)
      assert(task && !edited.has(cell))
      const field = job.prompt.split('\n').find((line) => line.startsWith('FEEDBACK='))
      assert(field)
      const { images, goal } = JSON.parse(field.slice('FEEDBACK='.length))
      assert.deepEqual(images, { base: 1, identity: cell === stand ? 1 : 2 })
      assert(goal.includes(JSON.stringify(task.regions)))
      for (const root of [...goals.open, ...goals.preserve]) {
        const check = root.checks[0]
        assert.equal(goal.includes(check.acceptance), check.trigger === cell)
      }
      const input = fs.readFileSync(job.attachImages![0])
      assert.deepEqual(input, originals.get(cell))
      const { width, height, rgba } = decodePng(input)
      for (const { left, top } of task.regions) rgba[4 * (top * width + left)]++
      const png = encodePng(width, height, rgba)
      edited.set(cell, png)
      const submission = path.join(job.logDir, JSON.parse(reply.response).submission)
      fs.writeFileSync(path.join(submission, 'candidate.png'), png)
      fs.writeFileSync(path.join(submission, 'master.xcf'), 'gimp xcf ' + cell)
      return reply
    },
  }
  for (const attempt of ['first', 'resume']) {
    const out = await produceRevision(ctx, plan, work, path.join(base, attempt), source, goals, 'repair', [])
    assert.deepEqual(log, ['production_plan', 'design_producer', 'design_producer'])
    assert.equal(ctx.budget.totalModelCalls, 3)
    for (const [cell, original] of originals) {
      assert.deepEqual(fs.readFileSync(path.join(source, 'originals', cell + '.png')), original)
      assert.deepEqual(fs.readFileSync(path.join(out, 'originals', cell + '.png')), edited.get(cell))
      assert.equal(fs.readFileSync(path.join(out, 'authors', cell + '.xcf'), 'utf8'), 'gimp xcf ' + cell)
    }
  }
})
