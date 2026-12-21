import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import test, { type TestContext } from 'node:test'
import { sameFile, readJson, writeJsonAtomic } from './shared/files.ts'
import { validatePipelineConfig } from './config.ts'
import { inspectArtwork, compareRepair, rejectedRegressions } from './design/micro.ts'
import type { DesignRound, DesignChoice } from './design/types.ts'
import type { RootRequirements } from './review/requirements.ts'
import { actorSpec } from './contracts/spec.ts'
import { standardPath } from './agent/studio.ts'
import { makeRectPng } from './test-fixtures/png.ts'
import { drawingObservations, roleFixture } from './test-fixtures/roles.ts'
import type { AgentContext } from './agent/tasks.ts'

function setup(t: TestContext) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-micro-test-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const file = (...names: string[]) => path.join(root, ...names)
  const { raw } = roleFixture(root)
  const config = validatePipelineConfig(raw, root)
  const spec = actorSpec({
    actorId: 'sample',
    name: 'artist',
    identity: 'identity',
    canvas: { width: 80, height: 120 },
    margin: 3,
    background: [233, 230, 227],
    primary: 'rest_blue',
    outfits: [{ id: 'blue', label: 'Blue', brief: 'blue shirt' }],
    poses: ['rest', 'wave'].map((id) => ({ id, label: id, brief: id, coverage: { blue: 'required' } })),
    optional: [],
    expressions: ['smile'],
    accessories: ['pin'],
  })
  const png = (v: number) => makeRectPng(80, 120, [14, 8, 64, 110], [61, 109, v, 255]).buf
  const macro = file('macro')
  fs.mkdirSync(file('macro', 'originals'), { recursive: true })
  fs.mkdirSync(file('macro', 'authors'))
  const choices: DesignChoice[] = spec.cells.map(({ id }, i) => {
    fs.writeFileSync(file('macro', 'originals', id + '.png'), png(135 + i))
    fs.writeFileSync(file('macro', 'authors', id + '.xcf'), 'gimp xcf ' + id)
    return { cell: id, camera: 'thigh', preserve: ['retain earrings'] }
  })
  writeJsonAtomic(file('macro', 'choices.json'), choices)
  fs.copyFileSync(standardPath, file('macro', 'standard.md'))
  const roleCalls: { role: string; prompt: string; count: number }[] = []
  const ok = { completed: true, summary: 'seen', findings: [], preferences: ['preference'] }
  const ctx = {
    config,
    emit: () => {},
    save: () => {},
    budget: { totalModelCalls: 0, maxCalls: 40 },
    roleRunner: async (job) => {
      const role = job.roleName
      roleCalls.push({ role, prompt: job.prompt!, count: job.attachImages!.length })
      let reply: unknown
      if (role === 'micro_compare')
        reply = { completed: true, decision: 'improved', evidence: 'resolved', regressions: [] }
      else if (role === 'micro_identity' || role === 'micro_inspect' || role === 'micro_game') {
        assert(!job.prompt!.includes('private scratch'))
        if (role === 'micro_game') assert.match(job.prompt!, /"camera":"thigh"/)
        else assert.doesNotMatch(job.prompt!, /"camera"|thigh/)
        const cell = path.basename(path.dirname(job.logDir))
        reply = { ...ok, ...(role === 'micro_inspect' ? drawingObservations : {}), checked: [cell] }
      } else {
        assert.equal(role, 'micro_cross')
        reply = { ...ok, checked: spec.cells.map((c) => c.id) }
      }
      return { response: JSON.stringify(reply) }
    },
  } satisfies AgentContext
  const input: DesignRound & { ctx: typeof ctx } = {
    ctx,
    round: 1,
    source: macro,
    dir: file('tasks'),
    out: file('result'),
    requirements: { open: [], preserve: [] },
    brief: {
      spec,
      reference: file('macro', 'originals', 'rest_blue.png'),
      background: file('background.png'),
      lines: ['short', 'long'],
      candidateCount: 2,
      behaviors: [
        {
          id: 'a',
          intent: 'greet',
          usage: 'event',
          cells: spec.cells.map((c) => c.id),
          cameras: ['thigh'],
          candidates: [],
        },
      ],
    },
    views: async ({ png, out, camera }) => {
      assert.equal(camera, 'thigh')
      const names = Array.from({ length: 6 }, (_, i) => {
        const n = path.join(out, i + '.png')
        fs.copyFileSync(png, n)
        return n
      })
      return { blind: names.slice(0, 2), game: names.slice(2), metrics: [] }
    },
  }
  return { input, file, roleCalls, choices, png, ok }
}
function requirement(name: string, trigger = 'wave_blue'): RootRequirements {
  return {
    rootCauseId: name,
    checks: [
      {
        trigger,
        title: 'finger',
        acceptance: name,
        notes: ['observed'],
        observations: [{ round: 1, id: name, source: 'micro_inspect' }],
      },
    ],
  }
}

test('精修获选稿可直接接受全套原尺寸、ADV、横向比对审校，重试只读匹配回执', async (t) => {
  const { input, file, roleCalls } = setup(t)
  const result = await inspectArtwork(input)
  assert.deepEqual(result.defects, [])
  assert.equal(result.preferences.length, 7)
  for (const id of ['rest_blue', 'wave_blue']) {
    for (let i = 0; i < 2; i++)
      assert(sameFile(file('result', 'blind', id, i + '.png'), file('macro', 'originals', id + '.png')))
    for (let i = 0; i < 4; i++)
      assert(sameFile(file('result', 'views', id, i + '.png'), file('macro', 'originals', id + '.png')))
  }
  assert.equal(roleCalls.length, 7)
  assert.deepEqual(
    roleCalls.filter((r) => r.role === 'micro_game').map((r) => r.count),
    [2, 2],
  )
  assert.deepEqual(
    roleCalls.filter((v) => v.role === 'micro_inspect').map((v) => v.count),
    [1, 1],
  )
  assert.equal(roleCalls.find((v) => v.role === 'micro_cross')!.count, 2)
  for (const id of ['rest_blue', 'wave_blue'])
    for (const [d, ext] of [
      ['authors', 'xcf'],
      ['originals', 'png'],
    ]) {
      assert(sameFile(file('macro', d, id + '.' + ext), file('result', d, id + '.' + ext)))
    }
  assert.deepEqual(
    (readJson(file('result', 'registration.json')) as { cell: string }[]).map((r) => r.cell),
    ['rest_blue', 'wave_blue'],
  )
  await inspectArtwork({ ...input, out: file('retry') })
  assert.equal(input.ctx.budget.totalModelCalls, 7)
})

test('每岗只看到指定图像，替换参考只失效身份检查，长对白仍在本地留证', async (t) => {
  const { input, file, png, roleCalls } = setup(t)
  input.brief.reference = file('ref.png')
  fs.writeFileSync(input.brief.reference, png(195))
  const prior = input.views
  input.views = async (v) => {
    const result = await prior(v)
    result.game.forEach((f, i) => fs.writeFileSync(f, png(61 + i)))
    return result
  }
  const reader = input.ctx.roleRunner
  input.ctx.roleRunner = async (job) => {
    const files = job.attachImages!
    const art = job.prompt!.includes('wave_blue') ? 136 : 135
    const expected = job.roleName === 'micro_game' ? [61, 63] : job.roleName === 'micro_cross' ? [135, 136] : [art]
    if (job.roleName === 'micro_identity') {
      assert(sameFile(files[0], input.brief.reference))
      assert.equal(files.length, 2)
      assert.deepEqual(fs.readFileSync(files[1]), png(art))
    } else
      assert.deepEqual(
        files.map((f) => fs.readFileSync(f)),
        expected.map(png),
      )
    return reader(job)
  }
  await inspectArtwork(input)
  assert.deepEqual(fs.readFileSync(file('result', 'views', 'wave_blue', '3.png')), png(64))
  roleCalls.length = 0
  fs.writeFileSync(input.brief.reference, png(200))
  await inspectArtwork({ ...input, out: file('repeat') })
  assert.deepEqual(
    roleCalls.map((r) => r.role),
    ['micro_identity', 'micro_identity'],
  )
})

test('从拒稿回读退步时核对原比较协议，再检查举证与结论', (t) => {
  const { input, file } = setup(t)
  const pathToReceipt = file('rejected', 'wave_blue', 'receipt.json')
  const output = input.ctx.config.outputs.micro_compare
  const check = () => rejectedRegressions([file('rejected')], 'wave_blue', output)
  const proof = { evidence: 'missing ear', requirement: 'retain both ears', exclusion: 'no overlap' }
  const reply = { completed: true, decision: 'regressed', evidence: 'lost silhouette', regressions: [proof] }
  writeJsonAtomic(pathToReceipt, { reply })
  assert.equal(check().length, 1)
  writeJsonAtomic(pathToReceipt, { reply: { ...reply, regressions: [{ ...proof, instruction: 'extra' }] } })
  assert.throws(check, /micro_compare.*regressions.*instruction/)
  writeJsonAtomic(pathToReceipt, { reply: { ...reply, regressions: [] } })
  assert.throws(check, /退步缺少举证/)
})

test('三项举证需分别填写，缺项或同文不写有效回执，单岗的局部发现可以独立成立', async (t) => {
  const { input, file, ok } = setup(t)
  const base = input.ctx.roleRunner
  const observation = {
    scope: 'micro',
    cell: 'wave_blue',
    condition: 'palm facing camera',
    title: 'reversed palm',
    evidence: 'thumb and little finger reversed',
    requirement: 'hand on left arm must be left',
    exclusion: 'all five fingers and the palm are visible',
    acceptance: 'correct order, preserve pose',
  }
  let finding: unknown
  input.ctx.roleRunner = async (job) => {
    if (job.roleName !== 'micro_inspect' || !job.prompt!.includes('wave_blue')) return base(job)
    return { response: JSON.stringify({ ...ok, ...drawingObservations, checked: ['wave_blue'], findings: [finding] }) }
  }
  for (const [i, [patch, reason]] of ([
    [{ requirement: '' }, /违反的要求/],
    [{ exclusion: undefined }, /micro_inspect.*findings.*exclusion/],
    [{ exclusion: observation.evidence }, /举证不能用相同文本/],
  ] as const).entries()) {
    finding = { ...observation, ...patch }
    await assert.rejects(inspectArtwork({ ...input, out: file('bad' + i) }), reason)
    assert(!fs.existsSync(file('tasks', 'micro_inspect', 'wave_blue', 'receipt.json')))
  }
  finding = observation
  const report = await inspectArtwork(input)
  assert.equal(report.defects.length, 1)
  assert.equal(report.defects[0].source, 'micro_inspect')
  for (const v of [observation.evidence, observation.requirement, observation.exclusion])
    assert(report.defects[0].evidence.some((e) => e.kind === 'note' && e.text.includes(v)))
})

test('原画岗须逐侧记录实际所见，空缺不缓存，观察不派工也不传给其他审校', async (t) => {
  const { input, file } = setup(t)
  const base = input.ctx.roleRunner
  let incomplete = true
  input.ctx.roleRunner = async (job) => {
    assert.doesNotMatch(job.prompt!, /private left hand/)
    const result = await base(job)
    if (job.roleName !== 'micro_inspect' || !incomplete) return result
    const partial = JSON.parse(result.response)
    partial.actorLeft = ' '
    return { response: JSON.stringify(partial) }
  }
  await assert.rejects(inspectArtwork({ ...input, out: file('partial') }), /原画观察 actorLeft/)
  assert(!fs.existsSync(file('tasks', 'micro_inspect', 'rest_blue', 'receipt.json')))
  incomplete = false
  const report = await inspectArtwork(input)
  assert.deepEqual(report.defects, [])
  const records = JSON.parse(fs.readFileSync(file('result', 'reviews.json'), 'utf8'))
  for (const r of records)
    assert.equal(r.actorLeft, r.role === 'micro_inspect' ? drawingObservations.actorLeft : undefined)
})

test('同格多项修复只发一次择优，保留目标和历史，候选退步不可替换', async (t) => {
  const { input, file, roleCalls, png } = setup(t)
  await inspectArtwork(input)
  roleCalls.length = 0
  const base = input.ctx.roleRunner
  input.ctx.roleRunner = async (job) => {
    const response = await base(job)
    if (job.roleName === 'micro_compare')
      return {
        response: JSON.stringify({
          completed: true,
          decision: 'improved',
          evidence: 'better',
          regressions: [
            { evidence: 'pin gone', requirement: 'keep pin', exclusion: 'same angle and no occlusion' },
          ],
        }),
      }
    return response
  }
  const goals = {
    open: [requirement('fix wrist'), requirement('fix fingertips'), requirement('other cell', 'rest_blue')],
    preserve: [requirement('keep cuff')],
  }
  const candidate = file('next')
  fs.writeFileSync(file('macro', 'originals', 'wave_blue.png'), png(182))
  await inspectArtwork({
    ...input,
    previous: input.out,
    round: 2,
    dir: file('jobs2'),
    out: candidate,
    requirements: goals,
  })
  for (const job of roleCalls) {
    assert(!['design_producer', 'micro_compare'].includes(job.role))
    assert.doesNotMatch(job.prompt, /retain earrings|fix wrist|fix fingertips|keep cuff|private scratch|stiff/)
  }
  assert.equal(
    await compareRepair(input.ctx, file('jobs2'), input.brief, input.out, candidate, goals, input.out),
    false,
  )
  assert.equal(
    await compareRepair(input.ctx, file('jobs2'), input.brief, input.out, candidate, goals, input.out),
    false,
  )
  const compared = roleCalls.filter((r) => r.role === 'micro_compare')
  assert.equal(compared.length, 1)
  // The initial and previous originals share one attachment.
  assert.equal(compared[0].count, 2)
  for (const note of ['retain earrings', 'greet', 'fix wrist', 'fix fingertips', 'keep cuff'])
    assert(compared[0].prompt.includes(note))
  assert.doesNotMatch(compared[0].prompt, /private scratch|other cell/)
  assert.equal(roleCalls.filter((r) => r.role === 'micro_inspect').length, 2)
  assert(!fs.existsSync(file('next', 'authors', 'wave_blue.xcf')))
  assert(sameFile(file('next', 'authors', 'rest_blue.xcf'), file('result', 'authors', 'rest_blue.xcf')))
  assert.deepEqual(fs.readFileSync(file('next', 'originals', 'wave_blue.png')), png(182))
  assert.deepEqual(fs.readFileSync(file('result', 'originals', 'wave_blue.png')), png(136))
})

test('独立初审后比较新旧并采用无退步候选，构图层问题仅作为独立观察记录', async (t) => {
  const { input, file, png, ok } = setup(t)
  await inspectArtwork({ ...input, out: file('initial') })
  input.previous = file('initial')
  input.round = 2
  input.dir = file('second')
  input.requirements.open = [requirement('independent finding')]
  fs.writeFileSync(file('macro', 'originals', 'wave_blue.png'), png(182))
  fs.writeFileSync(file('macro', 'authors', 'wave_blue.xcf'), 'gimp xcf new')
  const base = input.ctx.roleRunner
  input.ctx.roleRunner = async (job) => {
    if (job.roleName === 'micro_cross')
      return {
        response: JSON.stringify({
          ...ok,
          checked: ['wave_blue', 'rest_blue'],
          findings: [
            {
              scope: 'macro',
              cell: 'wave_blue',
              condition: 'visible',
              title: 'pose',
              evidence: 'hidden by crop',
              requirement: 'show prop',
              exclusion: 'entirely outside frame in both poses',
              acceptance: 'show prop',
            },
          ],
        }),
      }
    return base(job)
  }
  const result = await inspectArtwork(input)
  assert(!Object.hasOwn(result, 'returnTo'))
  assert(!Object.hasOwn(result, 'macroObservations'))
  assert.equal(result.defects[0].domain, '构图与表演')
  assert.equal(
    await compareRepair(
      input.ctx,
      input.dir,
      input.brief,
      input.previous,
      input.out,
      input.requirements,
      input.previous,
    ),
    true,
  )
  assert.equal(result.defects.length, 1)
  assert.equal(result.defects[0].trigger, 'wave_blue')
  assert.deepEqual(fs.readFileSync(file('result', 'originals', 'wave_blue.png')), png(182))
  assert.equal(fs.readFileSync(file('result', 'authors', 'wave_blue.xcf'), 'utf8'), 'gimp xcf new')
})

test('未覆盖的格、未核对的截图和缺失的交叉样本阻止精修放行', async (t) => {
  const { input, choices, file, ok } = setup(t)
  writeJsonAtomic(file('macro', 'choices.json'), choices.slice(0, 1))
  await assert.rejects(inspectArtwork(input), /未覆盖/)
  assert.equal(input.ctx.budget.totalModelCalls, 0)
  writeJsonAtomic(file('macro', 'choices.json'), choices)
  await assert.rejects(
    inspectArtwork({
      ...input,
      out: file('bad-screens'),
      views: async () => ({ game: [], blind: [], metrics: [] }),
    }),
    /实机审片/,
  )
  assert.equal(input.ctx.budget.totalModelCalls, 0)
  const base = input.ctx.roleRunner
  input.ctx.roleRunner = async (job) =>
    job.roleName === 'micro_cross' ? { response: JSON.stringify({ ...ok, checked: ['wave_blue'] }) } : base(job)
  await assert.rejects(inspectArtwork(input), /遗漏/)
  input.ctx.roleRunner = base
  assert.deepEqual((await inspectArtwork({ ...input, out: file('retry') })).defects, [])
})

test('独立验收只收角色参考、当前稿与实机截图，改选新图必须先审后修', async (t) => {
  const { input, file, choices, roleCalls, png } = setup(t)
  writeJsonAtomic(
    file('macro', 'choices.json'),
    choices.map((c) => ({ ...c, refine: ['private hint'] })),
  )
  await assert.rejects(inspectArtwork(input), /交接字段/)
  assert.equal(roleCalls.length, 0)
  writeJsonAtomic(file('macro', 'choices.json'), choices)
  await inspectArtwork(input)
  roleCalls.length = 0
  const current = png(203)
  fs.writeFileSync(file('macro', 'originals', 'wave_blue.png'), current)
  const base = input.ctx.roleRunner
  let checked = false
  input.ctx.roleRunner = async (job) => {
    if (job.roleName === 'micro_inspect' && job.prompt!.includes('wave_blue')) {
      assert.equal(job.attachImages!.length, 1)
      assert.deepEqual(fs.readFileSync(job.attachImages![0]), current)
    }
    if (job.roleName === 'micro_identity' && job.prompt!.includes('wave_blue')) {
      checked = true
      assert.equal(job.attachImages!.length, 2)
      assert(sameFile(job.attachImages![0], input.brief.reference))
      for (const f of job.attachImages!.slice(1)) assert.deepEqual(fs.readFileSync(f), current)
    }
    assert.doesNotMatch(job.prompt!, /private hint|old issue|retain earrings/)
    return base(job)
  }
  await inspectArtwork({
    ...input,
    round: 2,
    previous: input.out,
    dir: file('reopened'),
    out: file('revision'),
    requirements: { open: [requirement('old issue')], preserve: [] },
  })
  assert(checked)
  assert(!roleCalls.some((r) => ['design_producer', 'micro_compare'].includes(r.role)))
})

test('无可见变化的相同稿不发起择优，也不能替换前轮版本或销掉未结项', async (t) => {
  const { input, file, roleCalls } = setup(t)
  await inspectArtwork(input)
  const goals = {
    open: [requirement('clear index finger')],
    preserve: [],
  }
  const copy = file('second')
  await inspectArtwork({
    ...input,
    previous: input.out,
    round: 2,
    dir: file('jobs2'),
    out: copy,
    requirements: goals,
  })
  roleCalls.length = 0
  assert.equal(
    await compareRepair(input.ctx, file('jobs2'), input.brief, input.out, copy, goals, input.out),
    false,
  )
  assert.equal(roleCalls.length, 0)
  assert.equal(goals.open[0].checks[0].acceptance, 'clear index finger')
  fs.unlinkSync(file('second', 'views', 'wave_blue', '3.png'))
  await assert.rejects(
    compareRepair(input.ctx, file('jobs2'), input.brief, input.out, copy, goals, input.out),
    /返修截图/,
  )
  assert.equal(roleCalls.length, 0)
})

test('镜头渲染期间若修改图像，拒绝发起审校并保全原稿', async (t) => {
  const { input } = setup(t)
  const views: DesignRound['views'] = async (v) => {
    const result = await input.views(v)
    fs.appendFileSync(v.png, ' ')
    return result
  }
  const original = fs.readFileSync(input.brief.reference)
  await assert.rejects(inspectArtwork({ ...input, views }), /精修取景时原稿变化/)
  assert.equal(input.ctx.budget.totalModelCalls, 0)
  assert.deepEqual(fs.readFileSync(input.brief.reference), original)
})

test('未绑定的历史依据和过时美术标准均在制作前失败', async (t) => {
  const { input, file } = setup(t)
  await assert.rejects(
    inspectArtwork({
      ...input,
      requirements: { ...input.requirements, preserve: [requirement('ids', 'absent')] },
    }),
    /样本绑定/,
  )
  fs.appendFileSync(file('macro', 'standard.md'), 'changed')
  await assert.rejects(inspectArtwork(input), /美术标准变化/)
  assert.equal(input.ctx.budget.totalModelCalls, 0)
})

test('多行为共享一格只审一次，交付 PNG 不虚构旧稿母版', async (t) => {
  const { input, file, roleCalls } = setup(t)
  input.brief.behaviors.push({
    id: 'b',
    intent: 'wave with a cup',
    usage: 'event',
    cells: ['wave_blue'],
    cameras: ['thigh'],
    candidates: [],
  })
  fs.unlinkSync(file('macro', 'authors', 'wave_blue.xcf'))
  await inspectArtwork(input)
  assert.equal(roleCalls.filter((r) => r.role === 'micro_game').length, 2)
  assert.equal(roleCalls.filter((r) => r.role === 'micro_inspect').length, 2)
  for (const r of roleCalls.filter((v) => v.role === 'micro_game' || v.role === 'micro_inspect')) {
    assert.match(r.prompt, /greet/)
    assert.equal(r.prompt.includes('wave with a cup'), r.prompt.includes('wave_blue'))
  }
  assert(!fs.existsSync(file('result', 'authors', 'wave_blue.xcf')))
  assert(fs.existsSync(file('result', 'originals', 'wave_blue.png')))
})

test('任一格无法确定改善则整批不替换，返修比较只收去重后的原画', async (t) => {
  const { input, file, roleCalls, png } = setup(t)
  const views = input.views
  input.views = async (v) => {
    const result = await views(v)
    const tone = fs.readFileSync(v.png).equals(png(182)) ? 9 : 5
    result.game.forEach((file, i) => fs.writeFileSync(file, png(tone + i)))
    return result
  }
  const before = file('prior'),
    after = file('candidate')
  await inspectArtwork(input)
  fs.writeFileSync(file('macro', 'originals', 'wave_blue.png'), png(182))
  await inspectArtwork({ ...input, out: before, dir: file('review-prior'), previous: input.out })
  fs.writeFileSync(file('macro', 'originals', 'wave_blue.png'), png(204))
  fs.writeFileSync(file('macro', 'originals', 'rest_blue.png'), png(200))
  await inspectArtwork({ ...input, out: after, dir: file('review-now'), previous: before })
  const base = input.ctx.roleRunner
  roleCalls.length = 0
  input.ctx.roleRunner = async (job) => {
    const response = await base(job)
    const id = path.basename(path.dirname(job.logDir))
    const slots = JSON.parse(
      job
        .prompt!.split('\n')
        .find((s) => s.startsWith('VIEWS='))!
        .slice(6),
    )
    const sources = [slots.design, slots.prior, slots.candidate]
    assert.deepEqual(Object.keys(slots).sort(), ['candidate', 'design', 'prior'])
    assert.equal(job.attachImages!.length, id === 'rest_blue' ? 2 : 3)
    for (const [j, origin] of [input.out, before, after].entries()) {
      assert(sameFile(path.join(origin, 'originals', id + '.png'), job.attachImages![sources[j] - 1]))
    }
    return id === 'wave_blue'
      ? {
          response: JSON.stringify({
            completed: true,
            decision: 'uncertain',
            evidence: 'insufficient gain',
            regressions: [],
          }),
        }
      : response
  }
  const goals = { open: [requirement('wrist'), requirement('sleeve', 'rest_blue')], preserve: [] }
  assert.equal(await compareRepair(input.ctx, file('choice'), input.brief, before, after, goals, input.out), false)
  assert.equal(roleCalls.length, 2)
  assert.equal(roleCalls.filter((r) => r.prompt.includes('wrist')).length, 1)
  assert.equal(roleCalls.filter((r) => r.prompt.includes('sleeve')).length, 1)
})

test('退步判断不能缺举证，非法答复不可复用', async (t) => {
  const { input, file, png } = setup(t)
  await inspectArtwork(input)
  fs.writeFileSync(file('macro', 'originals', 'wave_blue.png'), png(180))
  const next = file('other')
  await inspectArtwork({ ...input, out: next, dir: file('other-dir'), previous: input.out })
  const goals = { open: [requirement('restore mark')], preserve: [] }
  const run = () => compareRepair(input.ctx, file('choice'), input.brief, input.out, next, goals, input.out)
  const base = input.ctx.roleRunner
  input.ctx.roleRunner = async () => ({
    response: JSON.stringify({ decision: 'regressed', evidence: 'outline', regressions: [], completed: true }),
  })
  await assert.rejects(run(), /退步缺少举证/)
  input.ctx.roleRunner = base
  assert.equal(await run(), true)
  const calls = input.ctx.budget.totalModelCalls
  const reg = readJson(file('other', 'registration.json')) as { transform: { left: number } }[]
  reg[0].transform.left++
  writeJsonAtomic(file('other', 'registration.json'), reg)
  await assert.rejects(run(), /注册|超出画布/)
  assert.equal(input.ctx.budget.totalModelCalls, calls)
})

test('实机和盲读只看已注册投影，原画、对照和母版仍是未变的源样本', async (t) => {
  const { decodePng } = await import('./image/png.ts')
  const { project } = await import('./image/matte.ts')
  const { input, file } = setup(t)
  const raw = makeRectPng(80, 120, [20, 1, 60, 100], [61, 109, 135, 255]).buf
  fs.writeFileSync(input.brief.reference, raw)
  const { image, transform } = project(input.brief.spec, decodePng(raw))
  assert(transform.top > 0)
  const runner = input.ctx.roleRunner
  input.ctx.roleRunner = async (job) => {
    if (job.prompt!.includes('rest_blue')) {
      const picture = fs.readFileSync(job.attachImages![0])
      if (job.roleName === 'micro_game') assert.deepEqual(decodePng(picture).rgba, image.rgba)
      else assert.deepEqual(picture, raw)
    }
    return runner(job)
  }
  await inspectArtwork(input)
  assert.deepEqual(fs.readFileSync(file('result', 'originals', 'rest_blue.png')), raw)
  assert(sameFile(file('result', 'authors', 'rest_blue.xcf'), file('macro', 'authors', 'rest_blue.xcf')))
  for (const view of ['blind', 'views'])
    assert.deepEqual(decodePng(fs.readFileSync(file('result', view, 'rest_blue', '0.png'))).rgba, image.rgba)
  assert(!fs.existsSync(file('result', 'registered', 'wave_blue.png')))
})

test('取景时配准副本被替换必须在送审前失败，保留原始画稿', async (t) => {
  const { input, roleCalls } = setup(t)
  const raw = makeRectPng(64, 96, [8, 7, 56, 87]).buf
  fs.writeFileSync(input.brief.reference, raw)
  const views: DesignRound['views'] = async (v) => {
    const result = await input.views(v)
    if (v.out.includes('rest_blue')) {
      assert(!fs.readFileSync(v.png).equals(raw))
      fs.writeFileSync(v.png, raw)
    }
    return result
  }
  await assert.rejects(inspectArtwork({ ...input, views }), /配准画面变化/)
  assert.deepEqual(fs.readFileSync(input.brief.reference), raw)
  assert.equal(roleCalls.length, 0)
})
