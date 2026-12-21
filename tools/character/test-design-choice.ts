import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import test, { type TestContext } from 'node:test'
import { compareDesign } from './design/choice.ts'
import type { DesignBrief } from './design/types.ts'
import { validatePipelineConfig } from './config.ts'
import { actorSpec } from './contracts/spec.ts'
import { decodePng } from './image/png.ts'
import { readJson, writeJsonAtomic } from './shared/files.ts'
import { BudgetExhaustedError, type AgentContext } from './agent/tasks.ts'
import { makeRectPng } from './test-fixtures/png.ts'
import { roleFixture } from './test-fixtures/roles.ts'
import { pathToFileURL } from 'node:url'
import { withBrowser } from '../../scripts/browser.ts'

const verdict = (choice: string) => ({
  completed: true,
  choice,
  motion: 'pose',
  style: 'cloth',
  expression: 'look',
  reason: 'gesture',
})
function fixture(t: TestContext, count = 1) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'nekos-choice-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true, maxRetries: 3 }))
  const config = validatePipelineConfig(roleFixture(root).raw, root)
  const poses = ['rest', 'hold']
    .slice(0, count)
    .map((id) => ({ id, label: id, brief: 'gesture', coverage: { red: 'required' } }))
  const spec = actorSpec({
    actorId: 'test',
    name: 'Test',
    identity: 'design identity',
    canvas: { width: 40, height: 80 },
    margin: 2,
    background: [233, 233, 233],
    primary: 'rest_red',
    poses,
    outfits: [{ id: 'red', label: 'Red', brief: 'scarf' }],
    optional: [],
    expressions: ['smile'],
    accessories: ['pin'],
  })
  const brief: DesignBrief = {
    spec,
    lines: ['short', 'long'],
    reference: 'hidden-name',
    background: 'hidden-path',
    candidateCount: 2,
    behaviors: [
      {
        id: 'behavior',
        cells: spec.cells.map((c) => c.id),
        intent: 'desired intent',
        usage: 'state',
        cameras: ['thigh'],
        candidates: [],
      },
    ],
  }
  const [dir, left, right] = ['review', 'before', 'after'].map((id) => path.join(root, id))
  const save = (base: string, sample: string, index: number, value: number) => {
    const file = path.join(
      base,
      index === 4 ? 'originals/' + sample + '.png' : 'views/' + sample + '/' + index + '.png',
    )
    fs.mkdirSync(path.dirname(file), { recursive: true })
    fs.writeFileSync(file, makeRectPng(40, 80, [1, 1, 39, 79], [value, 45, 67, 255]).buf)
    return file
  }
  for (const [side, base] of [left, right].entries()) {
    for (const [i, cell] of spec.cells.entries())
      for (let k = 0; k < 5; k++) save(base, cell.id, k, 20 + k + (i ? 0 : side * 20))
    writeJsonAtomic(
      path.join(base, 'choices.json'),
      spec.cells.map((c) => ({ cell: c.id, camera: 'thigh', preserve: ['secret instructions'] })),
    )
  }
  const ctx = {
    config,
    emit: () => {},
    save: () => {},
    budget: { totalModelCalls: 0, maxCalls: 10 },
    roleRunner: async (input) => ({
      response: JSON.stringify(verdict(path.basename(path.dirname(input.logDir)) === '0' ? 'B' : 'A')),
    }),
  } satisfies AgentContext
  const run = () => compareDesign(ctx, dir, brief, left, right)
  return { run, dir, ctx, brief, left, right, save }
}
test('择优前逐格校验共同镜头、完整交接字段与保留依据', async (t) => {
  const { run, ctx, brief, right } = fixture(t, 2)
  const file = path.join(right, 'choices.json')
  const first = { cell: 'rest_red', camera: 'thigh', preserve: ['pose'] }
  const second = { ...first, cell: 'hold_red' }
  const other = { ...brief.behaviors[0], id: 'other', cameras: [...brief.behaviors[0].cameras] }
  brief.behaviors[0].cameras.push('waist')
  brief.behaviors.push(other)
  for (const [rows, reason] of [
    [[first], /未覆盖/],
    [[first, first], /重复/],
    [[first, { ...second, cell: 'other' }], /未知/],
    [[first, { ...second, camera: 'waist' }], /未获授权/],
    [[first, { cell: second.cell, camera: second.camera }], /交接字段/],
    [[first, { ...second, extra: 'unexpected' }], /交接字段/],
    [[first, { ...second, preserve: [] }], /保留依据/],
    [[first, { ...second, preserve: ['  '] }], /保留依据/],
    [[first, { ...second, preserve: ['pose '] }], /首尾空格/],
    [[first, { ...second, preserve: ['pose', 'pose'] }], /保留依据重复/],
  ] as const) {
    writeJsonAtomic(file, rows)
    await assert.rejects(run(), reason)
  }
  assert.equal(ctx.budget.totalModelCalls, 0)
  writeJsonAtomic(file, [second, first])
  assert((await run()).adopt)
})

test('换序比较期间改写保留依据，不能发布择优决定', async (t) => {
  const { run, ctx, dir, right } = fixture(t)
  const runner = ctx.roleRunner
  ctx.roleRunner = async (job) => {
    writeJsonAtomic(path.join(right, 'choices.json'), [
      { cell: 'rest_red', camera: 'thigh', preserve: ['other'] },
    ])
    return runner(job)
  }
  await assert.rejects(run(), /选稿清单变化/)
  assert(!fs.existsSync(path.join(dir, 'decision.json')))
})

test('按变化格双序匿名比较，每次只送两张原画，保留人工视图，缓存复用和篡改保护', async (t) => {
  const { ctx, dir, run, save, right } = fixture(t, 2)
  const seen: number[][] = []
  ctx.roleRunner = async (input) => {
    assert.equal(input.roleName, 'design_choice')
    assert.match(input.prompt!, /desired intent/)
    assert.doesNotMatch(input.prompt!, /xywhZoom|mobileShort|desktopShort|mobileLong|desktopLong|cameras/)
    assert(!/hidden-name|secret instructions|hidden-path/.test(input.prompt!))
    const colors = input.attachImages!.map((file) => {
      assert.equal(path.dirname(file), input.cwd)
      assert.match(path.basename(file), /^sample-\d+\.png$/)
      const p = decodePng(fs.readFileSync(file))
      return p.rgba[4 * (10 * p.width + 10)]
    })
    seen.push(colors)
    return { response: JSON.stringify(verdict(colors[0] === 24 ? 'B' : 'A')) }
  }
  assert((await run()).adopt)
  assert.deepEqual(
    seen.sort((a, b) => a[0] - b[0]),
    [
      [24, 44],
      [44, 24],
    ],
  )
  const previous = readJson(path.join(dir, 'decision.json'))
  assert((await run()).adopt)
  assert.deepEqual(previous, readJson(path.join(dir, 'decision.json')))
  assert.equal(ctx.budget.totalModelCalls, 2)
  save(right, 'rest_red', 0, 12)
  await assert.rejects(run(), /发生变化/)
})
test('平局、难以判断、均不适合、按第一张投票时保留现用稿', async (t) => {
  for (const v of [verdict('A'), verdict('tie'), verdict('neither'), verdict('uncertain')]) {
    const { ctx, run } = fixture(t)
    ctx.roleRunner = async (i) => ({
      response: JSON.stringify(path.basename(path.dirname(i.logDir)) === '0' ? v : verdict('A')),
    })
    const answer = await run()
    assert(!answer.adopt)
    assert.equal(ctx.budget.totalModelCalls, 2)
  }
})
test('多格意见冲突不替换整批，拒收未完成或旧裁决字段', async (t) => {
  const { ctx, run, save, right } = fixture(t, 2)
  save(right, 'hold_red', 4, 148)
  ctx.roleRunner = async (i) => ({
    response: JSON.stringify(
      i.logDir.includes('hold_red')
        ? verdict('tie')
        : verdict(path.basename(path.dirname(i.logDir)) === '0' ? 'B' : 'A'),
    ),
  })
  assert(!(await run()).adopt)
  assert.equal(ctx.budget.totalModelCalls, 4)
  for (const [bad, reason] of [
    [{ ...verdict('B'), completed: false }, /设计换序比较不完整/],
    [{ ...verdict('B'), regressions: [] }, /design_choice.*regressions/],
    [verdict('X'), /设计换序比较不完整|design_choice.*choice/],
  ] as const) {
    const f = fixture(t)
    f.ctx.roleRunner = async () => ({ response: JSON.stringify(bad) })
    await assert.rejects(f.run, reason)
  }
})
test('同稿换镜头保留人工视图，混合候选只投不同原画的票且不能自动换稿', async (t) => {
  for (const count of [1, 2]) {
    const { dir, ctx, run, save, right, brief } = fixture(t, count)
    const id = count === 1 ? 'rest_red' : 'hold_red'
    brief.behaviors[0].cameras.push('waist')
    writeJsonAtomic(path.join(right, 'choices.json'), brief.spec.cells.map((c) => ({
      cell: c.id, camera: c.id === id ? 'waist' : 'thigh', preserve: ['secret instructions'],
    })))
    save(right, id, 4, 24)
    save(right, id, 0, 90)
    const result = await run()
    assert.equal(result.adopt, false)
    assert.match(result.reason, /取景/)
    assert.equal(ctx.budget.totalModelCalls, (count - 1) * 2)
    const { reports } = JSON.parse(fs.readFileSync(path.join(dir, 'decision.json'), 'utf8'))
    assert.deepEqual(reports.at(-1).results, [])
    assert.equal(reports.at(-1).comparison, 'view_only')
    if (count === 2) assert(reports[0].adopt)
    assert(fs.existsSync(path.join(dir, 'images', id, 'A-0.png')))
    assert(!fs.existsSync(path.join(dir, 'reviews', id)))
    assert.deepEqual(await run(), result)
    save(right, id, 0, 92)
    await assert.rejects(run(), /已送审图像发生变化/)
  }
})
test('换序比较时其他格原图变化无法复用', async (t) => {
  const other = fixture(t, 2)
  const initial = other.ctx.roleRunner
  other.ctx.roleRunner = async (i) => {
    other.save(other.right, 'hold_red', 4, 200)
    return initial(i)
  }
  await assert.rejects(other.run(), /未变格/)
})
test('同像素不扣费，丢图拒绝，单个调用额度不允许当成全组完成', async (t) => {
  const { ctx, run, right, save } = fixture(t)
  for (let i = 0; i < 5; i++) save(right, 'rest_red', i, 20 + i)
  assert(!(await run()).adopt)
  assert.equal(ctx.budget.totalModelCalls, 0)
  const f = fixture(t)
  fs.unlinkSync(path.join(f.left, 'views/rest_red/2.png'))
  await assert.rejects(f.run, /不存在/)
  assert.equal(f.ctx.budget.totalModelCalls, 0)
  const g = fixture(t)
  g.ctx.budget.maxCalls = 1
  await assert.rejects(g.run, BudgetExhaustedError)
  g.ctx.budget.maxCalls = 2
  assert((await g.run()).adopt)
  assert.equal(g.ctx.budget.totalModelCalls, 2)
})
test('匿名对照页切换视角和样本时保留人工意见，导出不改变裁决', async (t) => {
  const { run, right, dir, save } = fixture(t, 2)
  save(right, 'hold_red', 4, 73)
  await run()
  const file = path.join(dir, 'decision.json')
  const original = fs.readFileSync(file)
  await withBrowser(async ({ page, setViewport, errors }) => {
    await page.goto(pathToFileURL(path.join(dir, 'compare.html')).href)
    await setViewport(390, 844, { mobile: true })
    assert.equal(await page.locator('#modes button').count(), 6)
    await page.getByRole('button', { name: '局部放大' }).click()
    await page.evaluate(() => Promise.all([...document.images].map((image) => image.decode())))
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
    const vote = page.getByRole('button', { name: '选择 B' })
    await vote.click()
    await page.locator('#cells').selectOption({ index: 1 })
    await page.getByRole('button', { name: '均不合适' }).click()
    await page.locator('#cells').selectOption({ index: 0 })
    assert.equal(await vote.getAttribute('aria-pressed'), 'true')
    const [download] = await Promise.all([page.waitForEvent('download'), page.locator('#save').click()])
    const exported = JSON.parse(fs.readFileSync(await download.path(), 'utf8'))
    assert.deepEqual(exported.choices.map((v: { choice: string }) => v.choice), ['B', 'neither'])
    assert.deepEqual(errors, { consoleErrors: [], pageErrors: [] })
  })
  assert(fs.readFileSync(file).equals(original))
})
