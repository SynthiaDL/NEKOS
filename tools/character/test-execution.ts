import test from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { setup } from './test-fixtures/workflow.ts'
import { runArtPipeline } from './pipeline/run.ts'
import { nextExecution, startExecution } from './pipeline/execution.ts'
import { writeJsonAtomic } from './shared/files.ts'

test('同一任务重复续跑在派工前失败，不同目录可以继续制作', async (t) => {
  const { options, actorDir, log, read } = setup(t)
  const other = setup(t)
  const run = options.deps!.roleRunner!
  let entered!: () => void
  let release!: () => void
  const started = new Promise<void>((resolve) => { entered = resolve })
  const proceed = new Promise<void>((resolve) => { release = resolve })
  options.deps!.roleRunner = async (job) => {
    if (job.roleName === 'micro_game') {
      entered()
      await proceed
    }
    return run(job)
  }
  const first = runArtPipeline({ ...options, concurrency: 1, maxCalls: 2 })
  try {
    await Promise.race([started, first.then(() => assert.fail('未派发实机岗'))])
    const before = read('art-state.json')
    assert.equal(before.totalModelCalls, 1)
    await assert.rejects(runArtPipeline({ ...options, resume: true }), /任务正在运行/)
    const child = spawnSync(process.execPath, [
      path.join(import.meta.dirname, 'run-pipeline.ts'), '--actor-dir', actorDir, '--resume',
    ], { encoding: 'utf8', windowsHide: true, env: { ...process.env, CODEX_BIN: path.join(actorDir, 'missing') } })
    assert.notEqual(child.status, 0)
    assert.match(child.stderr, /任务正在运行/)
    assert.deepEqual(read('art-state.json'), before)
    const parallel = await runArtPipeline({ ...other.options, maxCalls: 1 })
    assert('status' in parallel && parallel.status === 'budget')
  } finally {
    release()
    await first
  }
  assert.deepEqual(log, ['micro_game', 'micro_inspect'])
  assert.equal(read('art-state.json').totalModelCalls, log.length)
  const done = await runArtPipeline({ ...options, resume: true, maxCalls: 5 })
  assert('status' in done && done.status === 'awaiting_review')
  assert.equal(log.length, 5)
})

test('执行记录不会被替换，较慢的启动者不能覆盖已结束的续跑', (t) => {
  const { actorDir } = setup(t)
  const finish = startExecution(actorDir, 1)
  const entry = path.join(actorDir, 'runs/1.json')
  const observed = fs.readFileSync(entry)
  finish()
  assert.deepEqual(fs.readFileSync(entry), observed)
  const older = nextExecution(actorDir)
  const newer = nextExecution(actorDir)
  startExecution(actorDir, newer)()
  assert.throws(() => startExecution(actorDir, older), /已由另一进程推进/)
  assert.equal(nextExecution(actorDir), 3)
})

test('进程在首次派工前异常退出后可以直接续跑', async (t) => {
  const { options, actorDir, read, log } = setup(t)
  const script = `
    import { runArtPipeline } from '${new URL('./pipeline/run.ts', import.meta.url).href}'
    await runArtPipeline({
      ...JSON.parse(process.argv[1]), quiet: true,
      onProgress() { process.exit(71) },
      deps: { roleRunner() { throw Error('unexpected dispatch') } }
    })
  `
  const child = spawnSync(process.execPath, ['--input-type=module', '-e', script, JSON.stringify({
    actorDir, configPath: options.configPath, designSpecPath: options.designSpecPath,
  })], { encoding: 'utf8', windowsHide: true })
  assert.equal(child.status, 71, child.stderr)
  assert.equal(read('art-state.json').totalModelCalls, 0)
  const done = await runArtPipeline({ ...options, resume: true, maxCalls: 5 })
  assert('status' in done && done.status === 'awaiting_review')
  assert.equal(log.length, 5)
})

test('只固定各岗位显式引用的输出协议，共用路径只保存一次，续跑拒绝协议变化', async (t) => {
  const { options, actorDir, base, log } = setup(t)
  const config = JSON.parse(fs.readFileSync(options.configPath!, 'utf8'))
  const custom = 'custom-read.json'
  assert(Object.hasOwn(config.roles.macro_read, 'schemaFile'))
  const old = path.join(base, config.roles.macro_read.schemaFile)
  fs.copyFileSync(old, path.join(base, custom))
  fs.writeFileSync(old, 'unused')
  config.roles.macro_read.schemaFile = custom
  writeJsonAtomic(options.configPath!, config)
  const run = options.deps!.roleRunner!
  let dispatched = false
  options.deps!.roleRunner = async (job) => {
    if (job.roleName === 'macro_read') {
      dispatched = true
      assert.equal(job.roleSpec.schemaFile.absolute, path.join(base, custom))
    }
    return run(job)
  }
  await runArtPipeline(options)
  assert(dispatched)
  const files = Object.values(config.roles as Record<string, { schemaFile: string }>).map((r) => r.schemaFile)
  assert(new Set(files).size < files.length)
  assert.deepEqual(fs.readdirSync(path.join(actorDir, 'inputs/contracts')).sort(), [...new Set(files)].sort())
  const before = log.length
  fs.appendFileSync(path.join(base, custom), ' ')
  await assert.rejects(runArtPipeline({ ...options, resume: true }), /设计输入已变化.*custom-read/)
  assert.equal(log.length, before)
})
