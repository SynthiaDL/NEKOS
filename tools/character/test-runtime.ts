import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { spawnSync } from 'node:child_process'
import { withBrowser } from '../../scripts/browser.ts'
import { parallel } from './shared/scheduler.ts'
import { ask } from './agent/ask.ts'
import { runIsolated } from './agent/request.ts'
import { BudgetExhaustedError, type AgentContext } from './agent/tasks.ts'
import { validatePipelineConfig } from './config.ts'
import { roleFixture } from './test-fixtures/roles.ts'

const reading = (completed: boolean, action = 'offer') => ({ completed, action, staging: 'one', mobile: 'visible' })

test('并发上限覆盖整个队列，取消后等待已启动任务并停止派发', async () => {
  const abort = new AbortController()
  const started: number[] = []
  const finished: number[] = []
  const result = parallel([1, 2, 3], 2, async id => {
    started.push(id)
    await Promise.resolve()
    if (id === 1) abort.abort(new Error('cancelled'))
    finished.push(id)
  }, { signal: abort.signal })
  await assert.rejects(result, /cancelled/)
  assert.deepEqual(started, [1, 2])
  assert.deepEqual(finished.sort(), [1, 2])
})

test('保存预算失败时不派工，已派发的失败计次，回执命中时不扣额度', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-batch-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  let calls = 0
  const ctx: AgentContext = {
    config: validatePipelineConfig(roleFixture(root).raw, root),
    budget: { totalModelCalls: 0, maxCalls: 2 },
    emit() {},
    save() { throw new Error('save failed') },
    async roleRunner() {
      calls++
      assert.equal(ctx.budget.totalModelCalls, calls)
      return { response: JSON.stringify(reading(calls > 1)) }
    },
  }
  const read = (id: string) => ask(ctx, 'macro_read', path.join(root, id), {}, [], (r) => {
    assert.deepEqual(r, reading(true), '模拟审校尚未完成')
    return r
  })
  await assert.rejects(read('one'), /save failed/)
  assert.equal(ctx.budget.totalModelCalls, 0)
  assert.equal(calls, 0)
  ctx.save = () => {}
  await assert.rejects(read('one'), /模拟审校尚未完成/)
  assert(!fs.existsSync(path.join(root, 'one', 'receipt.json')))
  assert.deepEqual(await read('one'), reading(true))
  assert.deepEqual(await read('one'), reading(true))
  await assert.rejects(read('two'), BudgetExhaustedError)
  assert.equal(ctx.budget.totalModelCalls, 2)
  assert.equal(calls, 2)
})

test('新答复与匹配回执都先过同一岗位协议，不转换字段或缓存无效结果', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-output-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const dir = path.join(root, 'review')
  const valid = reading(true)
  const ctx: AgentContext = {
    config: validatePipelineConfig(roleFixture(root).raw, root),
    budget: { totalModelCalls: 0, maxCalls: 2 },
    emit() {}, save() {},
    async roleRunner() {
      return { response: JSON.stringify(ctx.budget.totalModelCalls === 1 ? { ...valid, completed: 'true' } : valid) }
    },
  }
  let decoded = 0
  const read = () => ask(ctx, 'macro_read', dir, {}, [], reply => { decoded++; return reply })
  const file = path.join(dir, 'receipt.json')
  await assert.rejects(read(), /macro_read.*completed.*boolean/)
  assert.equal(decoded, 0)
  assert(!fs.existsSync(file))
  assert.deepEqual(await read(), valid)
  const stored = JSON.parse(fs.readFileSync(file, 'utf8'))
  assert.deepEqual(stored.request.roleSpec, ctx.config.roles.macro_read)
  assert.deepEqual(stored.request.schema, ctx.config.outputs.macro_read.readSchema())
  stored.reply.extra = 1
  for (const f of [file, path.join(dir, stored.job, 'submitted.json')])
    fs.writeFileSync(f, JSON.stringify(stored))
  await assert.rejects(read(), /macro_read.*多余字段 extra/)
  assert.equal(decoded, 1)
  assert.equal(ctx.budget.totalModelCalls, 2)
})

test('审校提交已保存但索引替换中断时只恢复本次提交，不重派、不覆盖旧索引或掩盖篡改', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-publish-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const dir = path.join(root, 'review')
  const image = path.join(root, 'proof.png')
  const receipt = path.join(dir, 'receipt.json')
  const pending = path.join(dir, 'receipt.pending.json')
  let calls = 0
  const ctx: AgentContext = {
    config: validatePipelineConfig(roleFixture(root).raw, root),
    budget: { totalModelCalls: 0, maxCalls: 2 },
    emit() {},
    save() {},
    async roleRunner() { return { response: JSON.stringify(reading(true, String(++calls))) } },
  }
  const read = (decode: (reply: unknown) => unknown = r => r) => ask(ctx, 'macro_read', dir, {}, [image], decode)
  fs.writeFileSync(image, 'first')
  const first = await read()
  fs.writeFileSync(image, 'second')
  const rename = fs.renameSync
  const hook = t.mock.method(fs, 'renameSync', (from: fs.PathLike, to: fs.PathLike) => {
    if (to === receipt) throw new Error('publish interrupted')
    rename(from, to)
  })
  await assert.rejects(read(), /publish interrupted/)
  hook.mock.restore()
  assert.deepEqual(JSON.parse(fs.readFileSync(receipt, 'utf8')).reply, first)
  const saved = fs.readFileSync(pending, 'utf8')
  const job = JSON.parse(saved).job
  const submission = path.join(dir, job, 'submitted.json')
  assert.equal(fs.readFileSync(submission, 'utf8'), saved)
  fs.appendFileSync(submission, ' ')
  await assert.rejects(read(), /审校回执已变化/)
  fs.writeFileSync(submission, saved)
  await assert.rejects(read(() => { throw new Error('decoder rejected') }), /decoder rejected/)
  fs.writeFileSync(image, 'third')
  await assert.rejects(read(), BudgetExhaustedError)
  fs.writeFileSync(image, 'second')
  assert.deepEqual(await read(), reading(true, '2'))
  assert.equal(fs.readFileSync(receipt, 'utf8'), saved)
  assert(!fs.existsSync(pending))
  fs.unlinkSync(receipt)
  await assert.rejects(read(), BudgetExhaustedError, '未关联的旧尝试不能自行恢复')
  assert.equal(calls, 2)
  assert.equal(ctx.budget.totalModelCalls, 2)
})

test('生产计划拒绝由岗位解码，成功解码后可复用', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-plan-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const ctx: AgentContext = {
    config: validatePipelineConfig(roleFixture(root).raw, root),
    budget: { totalModelCalls: 0, maxCalls: 1 },
    emit() {},
    save() {},
    async roleRunner() { return { response: '{"completed":false,"jobs":[]}' } },
  }
  const read = () => ask(ctx, 'production_plan', root, { BRIEF: 'task', GOALS: 'goals', LIMITS: 'limits' }, [], r => {
    assert.deepEqual(r, { completed: false, jobs: [] })
    return 'declined'
  })
  assert.equal(await read(), 'declined')
  assert.equal(await read(), 'declined')
  assert.equal(ctx.budget.totalModelCalls, 1)
})

test('取消浏览器操作会关闭会话，浏览器提前退出时在途操作失败', { timeout: 60_000 }, async () => {
  await assert.rejects(withBrowser(async () => assert.fail('已取消任务不得启动'), { signal: AbortSignal.abort() }),
    { name: 'AbortError' })
  const cancel = new AbortController()
  let disconnected = false
  await assert.rejects(withBrowser(async ({ page }) => {
    page.context().browser()!.once('disconnected', () => { disconnected = true })
    const pending = page.evaluate(() => new Promise<void>(() => {}))
    cancel.abort()
    return pending
  }, { signal: cancel.signal }), { name: 'AbortError' })
  assert(disconnected)
  let started = false
  await assert.rejects(withBrowser(async ({ page, cdp }) => {
    started = true
    await cdp.send('Browser.close')
    await page.evaluate(() => new Promise<void>(() => {}))
  }), /closed|destroyed|disconnected/i)
  assert(started)
})

test('隔离副本被改写时拒绝回执，销毁工作目录且不改变原件', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-source-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const image = path.join(root, 'private-name.png')
  fs.writeFileSync(image, 'original')
  const config = validatePipelineConfig(roleFixture(root).raw, root)
  let folder = ''
  let calls = 0
  await assert.rejects(runIsolated(async ({ cwd, attachImages }) => {
    folder = cwd
    assert.deepEqual(fs.readdirSync(cwd), ['sample-1.png'])
    fs.writeFileSync(attachImages![0], 'modified')
    return { response: '{}' }
  }, {
    roleName: 'micro_inspect', roleSpec: config.roles.micro_inspect, prompt: 'test',
    logDir: root, attachImages: [image],
  }, () => calls++), /任务输入发生变化/)
  assert.equal(calls, 1)
  assert(!fs.existsSync(folder))
  assert.equal(fs.readFileSync(image, 'utf8'), 'original')
})

test('离线审稿页脱离模型配置、提示词和执行器可用', t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-offline-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  fs.cpSync(path.join(import.meta.dirname, 'human'), path.join(dir, 'human'), { recursive: true })
  const page = spawnSync(process.execPath, ['--input-type=module', '-e',
    "import {renderReview} from './human/render.ts'; console.log(renderReview({name:'</script><script>injected'}))",
  ], { cwd: dir, encoding: 'utf8', windowsHide: true })
  assert.equal(page.status, 0, page.stderr)
  assert.match(page.stdout, /<style>/)
  assert.doesNotMatch(page.stdout, /__REVIEW_|<script>injected/)
})

test('复核附件缺失或变化时不能复用旧回执，复制失败也不会覆盖原证据', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-proof-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const files = ['a', 'b'].map(name => path.join(root, name))
  const dir = path.join(root, 'history')
  const config = validatePipelineConfig(roleFixture(root).raw, root)
  const ctx: AgentContext = {
    config,
    budget: { totalModelCalls: 0, maxCalls: 2 },
    emit() {},
    save() {},
    async roleRunner({ roleSpec }) {
      assert.equal(roleSpec.schemaFile.absolute, config.roles.design_history.schemaFile.absolute)
      return { response: JSON.stringify({
        completed: true, summary: 'call ' + ctx.budget.totalModelCalls, findings: [], omissions: [],
      }) }
    },
  }
  const request = () => ask(ctx, 'design_history', dir, {
    PREVIOUS: 'before', CURRENT: 'now', VIEWS: 'images',
  }, files, (r) => r)
  for (const file of files) fs.writeFileSync(file, 'original')
  const first = await request()
  fs.writeFileSync(files[0], 'changed')
  fs.unlinkSync(files[1])
  await assert.rejects(request(), /ENOENT/)
  for (const file of files) fs.writeFileSync(file, 'original')
  assert.deepEqual(await request(), first)
  assert.equal(ctx.budget.totalModelCalls, 1)
  fs.writeFileSync(files[0], 'changed')
  assert.notDeepEqual(await request(), first)
  assert.equal(ctx.budget.totalModelCalls, 2)
})
