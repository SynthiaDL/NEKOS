import fs from 'node:fs'
import path from 'node:path'
import os from 'node:os'
import assert from 'node:assert/strict'
import test, { type TestContext } from 'node:test'
import { readJson, sameFile, writeJsonAtomic } from './shared/files.ts'
import { validatePipelineConfig } from './config.ts'
import { createDesigns, inspectMacro } from './design/macro.ts'
import type { DesignRound } from './design/types.ts'
import { actorSpec } from './contracts/spec.ts'
import { BudgetExhaustedError, type AgentContext } from './agent/tasks.ts'
import { makeRectPng } from './test-fixtures/png.ts'
import { roleFixture } from './test-fixtures/roles.ts'

const staging = {
  balance: 'private support',
  actorLeft: 'private wrist L',
  actorRight: 'private wrist R',
  contact: 'private overlap',
  readability: 'private focus',
}

function fixture(t: TestContext) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'macro-test-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const config = validatePipelineConfig(roleFixture(root).raw, root)
  const cell = 'stand_blue'
  const spec = actorSpec({
    actorId: 'fixture',
    name: 'test',
    identity: 'silver scarf',
    primary: cell,
    canvas: { width: 80, height: 120 },
    margin: 3,
    background: [220, 221, 222],
    outfits: [{ id: 'blue', label: 'blue', brief: 'coat' }],
    poses: [{ id: 'stand', label: 'standing', brief: 'stand still', coverage: { blue: 'required' } }],
    optional: [],
    expressions: ['grin'],
    accessories: ['badge'],
  })
  const png = (n: number) => {
    const file = path.join(root, n + '.png')
    fs.writeFileSync(file, makeRectPng(80, 120, [n + 5, 5, 66, 115], [100, 90 + n, 60, 255]).buf)
    return file
  }
  const ref = png(0),
    one = png(1),
    two = png(2)
  const seen: string[] = []
  const choice = { completed: true, preserve: ['weight'], summary: 'stable', defects: [] }
  const ctx = {
    config,
    emit() {},
    save() {},
    budget: { totalModelCalls: 0, maxCalls: 18 },
    roleRunner: async (job) => {
      seen.push(job.roleName)
      const answer = (v: unknown) => ({ response: JSON.stringify(v) })
      if (job.roleName === 'macro_plan') {
        assert.match(job.prompt!, /lift coffee/)
        assert.match(job.prompt!, /targetCuts/)
        return answer({ plans: [{ direction: 'turn slightly', camera: 'thigh', staging }] })
      }
      if (job.roleName === 'design_producer') {
        assert.match(job.prompt!, /turn slightly/)
        for (const cue of Object.values(staging)) assert(job.prompt!.includes(cue))
        const key = '1'.repeat(32),
          folder = path.join(job.logDir, key)
        fs.mkdirSync(folder)
        fs.copyFileSync(two, path.join(folder, 'candidate.png'))
        fs.writeFileSync(path.join(folder, 'master.xcf'), 'gimp xcf v001')
        return answer({ submission: key, summary: 'private producer note' })
      }
      assert.equal(job.roleSpec.sandbox, 'read-only')
      assert(!job.prompt?.includes('private producer note'))
      for (const cue of Object.values(staging)) assert(!job.prompt?.includes(cue))
      if (job.roleName === 'macro_read') {
        assert.equal(job.prompt, 'macro_read')
        assert.equal(job.attachImages!.length, 2)
        assert.deepEqual(fs.readdirSync(job.cwd), ['sample-1.png', 'sample-2.png'])
        assert(!sameFile(job.attachImages![0], ref))
        return answer({
          completed: true,
          action: 'offers a hot drink',
          staging: 'to the viewer',
          mobile: 'visible',
        })
      }
      assert.equal(job.roleName, 'macro_pick')
      assert.match(job.prompt!, /offers a hot drink/)
      assert.match(job.prompt!, /lift coffee/)
      assert.equal(job.attachImages!.length, 2)
      assert.match(job.prompt!, /offer a drink/)
      assert(!job.prompt!.includes('historic defect'))
      assert(!job.prompt!.includes('producer only'))
      return answer(choice)
    },
  } satisfies AgentContext
  const input: Omit<DesignRound, 'source'> = {
    ctx,
    dir: path.join(root, 'one'),
    out: path.join(root, 'one', 'draft'),
    round: 1,
    requirements: { open: [], preserve: [] },
    brief: {
      spec,
      reference: ref,
      background: png(3),
      lines: ['short', 'longer'],
      candidateCount: 2,
      behaviors: [
        {
          id: 'serve',
          intent: 'lift coffee',
          usage: 'event',
          cells: [cell],
          cameras: ['thigh', 'waist'],
          candidates: [
            { png: one, camera: 'thigh' },
            { png: two, camera: 'thigh' },
          ],
        },
        { id: 'ask', intent: 'offer a drink', usage: 'state', cells: [cell], cameras: ['thigh'], candidates: [] },
      ],
    },
    views: async () => {
      throw new Error('宏观不重复渲染已登记的镜头')
    },
  }
  const create = () => createDesigns(ctx, path.join(root, 'initial'), input.brief)
  const prep = (out: string) => {
    const [first] = input.brief.spec.cells
    for (const { id } of input.brief.spec.cells) {
      for (const [name, n] of [
        ['blind', 2],
        ['views', 4],
      ] as const) {
        const target = path.join(out, name, id)
        fs.mkdirSync(target, { recursive: true })
        for (let i = 0; i < n; i++)
          fs.copyFileSync(path.join(out, 'originals', id + '.png'), path.join(target, i + '.png'))
      }
    }
    writeJsonAtomic(path.join(out, 'registration.json'), [
      { cell: first.id, metrics: {}, reason: 'producer only' },
    ])
    return { ...input, out, dir: path.join(root, 'checks', path.basename(out)) }
  }
  return { root, ctx, input, one, two, seen, choice, create, prep }
}

test('已有候选由各自独立的宏观审校核验，多个行为共享同格，每份稿的证据均可追溯', async (t) => {
  const { ctx, create, prep, one, two, seen } = fixture(t)
  const sets = await create()
  assert.equal(sets.length, 2)
  assert.equal(ctx.budget.totalModelCalls, 0)
  for (const [i, file] of [one, two].entries()) {
    assert(sameFile(file, path.join(sets[i], 'originals/stand_blue.png')))
    assert.deepEqual(readJson(path.join(sets[i], 'choices.json')), [
      { cell: 'stand_blue', camera: 'thigh', preserve: ['stand still', 'coat', 'lift coffee', 'offer a drink'] },
    ])
    const sample = prep(sets[i])
    const result = await inspectMacro(sample)
    assert.deepEqual(result, {
      defects: [],
      choices: [{ cell: 'stand_blue', camera: 'thigh', preserve: ['weight'] }],
    })
    assert.deepEqual(result, await inspectMacro(sample))
  }
  assert.deepEqual(seen, ['macro_read', 'macro_pick', 'macro_read', 'macro_pick'])
  assert.equal(ctx.budget.totalModelCalls, 4)
})

test('有可修问题的候选继续保留，其他合格稿也不会替它销账', async (t) => {
  const { ctx, one, two, choice, create, prep } = fixture(t)
  const runner = ctx.roleRunner
  const issue = {
    title: 'tray hidden',
    trigger: 'short dialogue',
    acceptance: 'show rim',
    evidence: 'rim below UI',
    requirement: 'show offered coffee',
    exclusion: 'same in long shot',
  }
  ctx.roleRunner = async (job) =>
    job.roleName === 'macro_pick' && sameFile(job.attachImages![1], one)
      ? { response: JSON.stringify({ ...choice, defects: [issue] }) }
      : runner(job)
  const sets = await create()
  const bad = await inspectMacro(prep(sets[0]))
  const good = await inspectMacro(prep(sets[1]))
  assert.equal(bad.defects.length, 1)
  assert.equal(bad.defects[0].trigger, 'stand_blue')
  assert.equal(bad.defects[0].acceptance, issue.acceptance)
  assert.equal(bad.defects[0].evidence.length, 4)
  assert.deepEqual(good.defects, [])
  assert(sameFile(one, path.join(sets[0], 'originals/stand_blue.png')))
  assert(sameFile(two, path.join(sets[1], 'originals/stand_blue.png')))
})

test('宏观允许单稿，不能用同一套原图和同一镜头冒充多个候选', async (t) => {
  const { ctx, one, input, create } = fixture(t)
  const req = input.brief.behaviors[0]
  req.candidates[1].png = one
  await assert.rejects(create(), /整套构图和镜头重复/)
  req.candidates.pop()
  input.brief.candidateCount = 1
  assert.equal((await create()).length, 1)
  assert.equal(ctx.budget.totalModelCalls, 0)
})

test('不完整行为或共用镜头冲突拒绝生成，已有稿预检不得触发审校', async (t) => {
  const { one, input, ctx, create } = fixture(t)
  const req = input.brief.behaviors[0]
  req.candidates[1].camera = 'waist'
  await assert.rejects(create(), /未获授权/)
  req.candidates.pop()
  fs.writeFileSync(one, makeRectPng(80, 120, [0, 5, 62, 105]).buf)
  await assert.rejects(create(), /触边/)
  input.brief.behaviors = []
  await assert.rejects(create(), /未指定行为/)
  assert.equal(ctx.budget.totalModelCalls, 0)
})

test('按需补稿，断点只从上次成功岗位续跑，母版和输入被修改时拒绝复用', async (t) => {
  const { input, ctx, create, one, two, seen } = fixture(t)
  input.brief.behaviors[0].candidates.pop()
  ctx.budget.maxCalls = 1
  await assert.rejects(create(), BudgetExhaustedError)
  ctx.budget.maxCalls = 2
  const sets = await create()
  assert.deepEqual(await create(), sets)
  assert.deepEqual(seen, ['macro_plan', 'design_producer'])
  assert(sameFile(one, path.join(sets[0], 'originals/stand_blue.png')))
  assert(sameFile(two, path.join(sets[1], 'originals/stand_blue.png')))
  const master = path.join(sets[1], 'authors/stand_blue.xcf')
  assert.equal(fs.readFileSync(master, 'utf8'), 'gimp xcf v001')
  fs.appendFileSync(master, 'x')
  await assert.rejects(create(), /初始候选发生变化/)
  assert.equal(ctx.budget.totalModelCalls, 2)
})

test('没有历史或其他候选泄漏，盲读只能看无对白图，知情审校只接收原始要求', async (t) => {
  const { ctx, one, two, create, prep } = fixture(t)
  const sample = prep((await create())[0])
  const checks = [
    {
      trigger: 'stand_blue',
      observations: [],
      notes: [],
      title: 'historic defect',
      acceptance: 'historic defect',
    },
  ]
  sample.requirements = { open: [{ rootCauseId: 'historic defect', checks }], preserve: [] }
  writeJsonAtomic(path.join(sample.out, 'choices.json'), [
    { cell: 'stand_blue', camera: 'thigh', preserve: ['producer only'] },
  ])
  const runner = ctx.roleRunner
  ctx.roleRunner = async (job) => {
    if (job.roleName === 'macro_read') for (const f of job.attachImages!) assert(sameFile(f, two))
    else if (job.roleName === 'macro_pick') {
      assert(sameFile(one, job.attachImages![1]))
      assert(sameFile(job.attachImages![0], sample.brief.background))
      assert.equal(job.attachImages!.length, 2)
    }
    return runner(job)
  }
  for (const folder of ['blind', 'views']) {
    const dir = path.join(sample.out, folder, 'stand_blue')
    for (const file of fs.readdirSync(dir))
      fs.copyFileSync(folder === 'blind' ? two : sample.brief.background, path.join(dir, file))
  }
  assert.deepEqual((await inspectMacro(sample)).choices[0].preserve, ['weight'])
})

test('宏观不能下达修法或比较其他候选，空证据与伪通过都不能缓存', async (t) => {
  const { ctx, choice, create, prep } = fixture(t)
  const sample = prep((await create())[0])
  const runner = ctx.roleRunner
  const reject = async (answer: unknown, reason: RegExp) => {
    ctx.roleRunner = async (job) =>
      job.roleName === 'macro_pick' ? { response: JSON.stringify(answer) } : runner(job)
    await assert.rejects(inspectMacro(sample), reason)
  }
  await reject({ ...choice, refine: ['change hand'] }, /macro_pick.*refine/)
  await reject({ ...choice, selected: 1 }, /macro_pick.*selected/)
  await reject({ ...choice, preserve: [] }, /缺少已成立/)
  await reject(
    {
      ...choice,
      defects: [
        {
          title: 'bad',
          trigger: 'screen',
          acceptance: 'change',
          evidence: 'same',
          requirement: 'same',
          exclusion: 'same',
        },
      ],
    },
    /举证/,
  )
  ctx.roleRunner = runner
  assert.deepEqual((await inspectMacro(sample)).defects, [])
})

test('未覆盖所有格的证据不得发送读图岗', async (t) => {
  const { ctx, create, prep } = fixture(t)
  const sample = prep((await create())[0])
  fs.unlinkSync(path.join(sample.out, 'views/stand_blue/3.png'))
  await assert.rejects(inspectMacro(sample), /不存在/)
  assert.equal(ctx.budget.totalModelCalls, 0)
})

test('多格可以共享部分相同画面，已有图像可按实际镜头探索，顺序不产生额外候选', async (t) => {
  const { ctx, input, create, one, two } = fixture(t)
  const { spec, behaviors } = input.brief
  const next = { ...spec.cells[0], id: 'stand_red', outfit: { id: 'red', label: 'red', brief: 'scarf' } }
  spec.cells.push(next)
  behaviors.push({
    id: 'stand',
    intent: 'wait',
    usage: 'state',
    cells: [next.id],
    cameras: ['full', 'waist'],
    candidates: [
      { png: one, camera: 'full' },
      { png: one, camera: 'full' },
    ],
  })
  const sets = await create()
  assert.equal(sets.length, 2)
  assert(sameFile(two, path.join(sets[1], 'originals/stand_blue.png')))
  for (const set of sets) assert(sameFile(one, path.join(set, 'originals/stand_red.png')))
  assert.equal(ctx.budget.totalModelCalls, 0)
  const other = fixture(t)
  const { behaviors: shots } = other.input.brief
  shots[1].cameras.push('waist')
  shots[0].candidates[1] = { ...shots[0].candidates[0], camera: 'waist' }
  assert.equal((await other.create()).length, 2)
})

test('全新单稿也经构图规划，缺失或重复方案不得直接投入绘画', async (t) => {
  const { ctx, input, create, seen } = fixture(t)
  input.brief.behaviors[0].candidates = []
  const run = ctx.roleRunner
  ctx.roleRunner = async (job) =>
    job.roleName === 'macro_plan'
      ? { response: JSON.stringify({ plans: [1, 2].map(() => ({ direction: 'same', camera: 'thigh', staging })) }) }
      : run(job)
  await assert.rejects(create(), /重复构图计划/)
  ctx.roleRunner = run
  await assert.rejects(create(), /构图计划数量不符/)
  input.brief.candidateCount = 1
  const sets = await create()
  assert.equal(sets.length, 1)
  assert.equal(seen.filter((s) => s === 'design_producer').length, 1)
})

test('缺项、空白或越权动作设计不送画，合规计划只给制作岗', async (t) => {
  const { input, ctx, create, seen, prep } = fixture(t)
  input.brief.behaviors[0].candidates.pop()
  const run = ctx.roleRunner
  const invalid = async (value: unknown, reason: RegExp) => {
    ctx.roleRunner = async (job) =>
      job.roleName === 'macro_plan'
        ? { response: JSON.stringify({ plans: [{ direction: 'turn slightly', camera: 'thigh', staging: value }] }) }
        : run(job)
    await assert.rejects(create(), reason)
  }
  const { actorLeft, ...partial } = staging
  await invalid(partial, /macro_plan.*staging.*actorLeft/)
  await invalid({ ...staging, actorRight: ' ' }, /actorRight/)
  await invalid({ ...staging, skipReview: true }, /macro_plan.*staging.*skipReview/)
  assert.deepEqual(seen, [])
  ctx.roleRunner = run
  const sets = await create()
  await inspectMacro(prep(sets[1]))
  assert.equal(seen.filter((s) => s === 'design_producer').length, 1)
})

test('首稿预检失败保留工作室证据，续跑重用构图并重新制作', async (t) => {
  const { input, create, seen, two, root } = fixture(t)
  input.brief.behaviors[0].candidates.pop()
  const good = fs.readFileSync(two)
  fs.writeFileSync(two, makeRectPng(80, 120, [0, 5, 61, 105]).buf)
  await assert.rejects(create(), /触边/)
  const dir = path.join(root, 'initial', 'production', 'stand_blue', 'drawing-0')
  assert.equal(fs.existsSync(path.join(dir, 'paint.json')), false)
  assert(fs.readdirSync(dir).some((n) => n.startsWith('job-')))
  fs.writeFileSync(two, good)
  const sets = await create()
  assert(sameFile(two, path.join(sets[1], 'originals/stand_blue.png')))
  assert.deepEqual(seen, ['macro_plan', 'design_producer', 'design_producer'])
})
