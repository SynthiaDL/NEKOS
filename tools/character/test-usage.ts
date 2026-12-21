import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import test, { type TestContext } from 'node:test'
import { writeJsonAtomic } from './shared/files.ts'
import { actorUsage } from './usage.ts'

function fixture(t: TestContext, calls: number) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-usage-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const state = { kind: 'art-design', root, totalModelCalls: calls, maxCalls: 12 }
  writeJsonAtomic(path.join(root, 'art-state.json'), state)
  function write(file: string, ...events: unknown[]) {
    const location = path.join(root, file)
    fs.mkdirSync(path.dirname(location), { recursive: true })
    fs.writeFileSync(location, events.map((e) => JSON.stringify(e)).join('\n'))
    return location
  }
  return { root, state, write }
}

const turn = { type: 'turn.completed', usage: { input_tokens: 8, cached_input_tokens: 5, output_tokens: 4 } }
const tool = { type: 'tool_call', tool: 'image_generation' }

test('设计任务按批次、岗位和候选统计，排除封存副本和无关目录', async (t) => {
  const { root, write } = fixture(t, 6)
  const dir = 'design/initial/work/inputs/production/candidates/plan/'
  write(dir + 'attempt-x/macro_plan.events.jsonl', turn)
  write(dir + 'attempt-x/submitted.json', { job: 'attempt-x' })
  write(dir + 'receipt.json', { job: 'attempt-x' })
  const mcp = (tool: string, status: string) => ({
    type: 'item.completed',
    item: { type: 'mcp_tool_call', server: 'artwork', tool, status },
  })
  for (const round of ['initial', 'repair-2', 'explore-1']) {
    const base = 'design/' + round + '/work/'
    const folder =
      base + (round === 'initial' ? 'inputs/production/a/drawing-0/' : 'candidates/' + round + '-1/workers/stand_blue/')
    write(folder + 'job-paint/events.jsonl', mcp('preview', 'completed'), mcp('paint', 'failed'), turn)
    write(folder + 'job-paint/response.json', {})
    write(folder + 'paint.json', { job: 'job-paint' })
  }
  for (const dir of [
    'design/repair-0/work',
    'design/initial/attempt-x/evidence/receipts',
    'design/initial/attempt-x/sealed/receipts',
    'design/other/work',
    'other/initial/work',
  ])
    write(dir + '/macro_plan.events.jsonl', turn)

  const report = await actorUsage(root)
  assert.equal(report.kind, 'art-design')
  assert.equal(report.checkpointCalls, 6)
  assert.equal(report.remainingCalls, 6)
  assert.equal(report.checkpointMinusLogs, 2)
  assert.equal(report.observed.logs, 4)
  assert.equal(report.observed.missingReceipt, 0)
  assert.equal(report.observed.unlinkedJobs, 0)
  assert.equal(report.observed.retryLogs, 0)
  assert.equal(report.groups['design/initial'].logs, 2)
  assert.equal(report.groups['design/repair-2/design_producer'].logs, 1)
  assert.equal(report.roles.design_producer.logs, 3)
  assert.deepEqual(report.roles.design_producer.mcp['artwork/preview'], { completed: 3, failed: 0 })
  assert.deepEqual(report.observed.mcp['artwork/paint'], { completed: 0, failed: 3 })
  assert.deepEqual(Object.keys(report.candidates), ['design/explore-1/explore-1-1', 'design/repair-2/repair-2-1'])
  assert.equal(report.candidates['design/explore-1/explore-1-1'].output, 4)
  assert.equal(report.observed.uncachedInput, 12)
  assert.equal(report.observed.cachedInput, 20)
  assert.equal(report.observed.input, 32)
  assert.equal(report.observed.cachedFraction, 5 / 8)
})

test('并行工作室按文件时间合并跨度，未被选中的尝试仍计入用量', async (t) => {
  const { root, write } = fixture(t, 3)
  const files = ['a', 'b'].map((cell) => {
    const dir = 'design/initial/work/inputs/production/' + cell + '/drawing-0/'
    write(dir + 'paint.json', { job: 'job-ok' })
    write(dir + 'job-ok/response.json', {})
    return write(
      dir + 'job-ok/events.jsonl',
      { type: 'item.started', item: tool },
      { type: 'item.completed', item: tool },
      turn,
    )
  })
  const first = Math.min(...files.map((f) => fs.statSync(f).birthtimeMs))
  for (const f of files) fs.utimesSync(f, first / 1000, first / 1000 + 20)
  const window = (await actorUsage(root)).roles.design_producer.window!
  assert(Math.abs(window.spanMs - 20000) < 5)
  assert.equal(window.peakConcurrent, 2)
  assert.equal(window.spanMs, window.busyMs)
  const runtime = files.reduce((sum, f) => {
    const s = fs.statSync(f)
    return sum + (s.mtimeMs - s.birthtimeMs)
  }, 0)
  assert.equal(window.workerMs, Math.round(runtime))
  write('design/initial/work/inputs/production/a/drawing-0/job-old/events.jsonl', turn)
  const counts = (await actorUsage(root)).roles.design_producer
  assert.equal(counts.imageGenerations, 2)
  assert.equal(counts.output, 12)
  assert.equal(counts.unlinkedJobs, 1)
  assert.equal(counts.missingReceipt, 1)
  assert.equal(counts.retryLogs, 1)
})

test('跨轮复核和归并分别识别重试，复用回执不产生新调用', async (t) => {
  const { root, write } = fixture(t, 4)
  const review = 'design/repair-1/work/candidates/repair-1-1/review/'
  const history = review + 'history/a/'
  write(history + 'attempt-old/design_history.events.jsonl', { type: 'turn.failed' })
  write(history + 'attempt-ok/design_history.events.jsonl', turn)
  write(history + 'attempt-ok/submitted.json', { job: 'attempt-ok' })
  write(history + 'receipt.json', { job: 'attempt-ok' })
  const group = review + 'design-group/group-0/'
  write(group + 'design_group.events.jsonl', { ...turn, type: 'turn.failed' })
  write(group + 'attempt-second/design_group.events.jsonl', turn)
  write(group + 'receipt.json.prior-123', {})
  write(group + 'receipt.json', {})
  const cached = { job: 'attempt-cache', reusedFrom: 'previous' }
  write(review + 'micro_inspect/a/attempt-cache/submitted.json', cached)
  write(review + 'micro_inspect/a/receipt.json', cached)
  const report = await actorUsage(root)
  assert.equal(report.archivedReceipts, 1)
  assert.equal(report.reusedReceipts, 1)
  assert.equal(report.checkpointMinusLogs, 0)
  assert.equal(report.observed.retryLogs, 2)
  assert.equal(report.roles.design_history.retryLogs, 1)
  assert.equal(report.roles.design_group.retryLogs, 1)
  assert.equal(report.roles.design_group.missingReceipt, 0)
  assert.equal(report.observed.missingReceipt, 1)
  assert.equal(report.observed.unlinkedJobs, 1)
  assert.equal(report.observed.unfinishedLogs, 2)
  assert.equal(report.observed.failedTurns, 2)
  assert.equal(report.observed.output, 12)
})

test('用量不全或日志损坏时只统计可核实的数字', async (t) => {
  const { root, write } = fixture(t, 2)
  const base = 'design/initial/work/candidates/initial-1/review/micro_inspect/'
  write(
    base + 'a/attempt-x/micro_inspect.events.jsonl',
    turn,
    { type: 'turn.completed' },
    { ...turn, usage: { ...turn.usage, cached_input_tokens: 10 } },
  )
  fs.writeFileSync(write(base + 'a/receipt.json'), '{')
  fs.writeFileSync(write(base + 'b/attempt-x/micro_inspect.events.jsonl'), '{')
  const counts = (await actorUsage(root)).roles.micro_inspect
  assert.equal(counts.logs, 2)
  assert.equal(counts.unlinkedJobs, 2)
  assert.equal(counts.retryLogs, 0)
  assert.equal(counts.unreadableLogs, 1)
  assert.equal(counts.missingUsage, 2)
  assert.equal(counts.output, 4)
})

test('日志末行损坏会撤销整份用量及工具统计，不污染其他日志或分组', async (t) => {
  const { root, write } = fixture(t, 2)
  const base = 'design/initial/work/candidates/initial-1/'
  const event = { type: 'item.completed', item: { type: 'mcp_tool_call', tool: 'draw', status: 'completed' } }
  const file = write(
    base + 'a/events.jsonl',
    event,
    { type: 'item.completed', item: tool },
    { type: 'item.completed', item: { type: 'command_execution', status: 'failed' } },
    { ...turn, type: 'turn.failed' },
    turn,
    { type: 'item.completed', item: { type: 'reasoning', content: 'x'.repeat(1024 * 1024) } },
  )
  fs.appendFileSync(file, '\n{')
  write(base + 'b/events.jsonl', event, turn)
  const report = await actorUsage(root)
  for (const counts of [report.observed, report.candidates['design/initial/initial-1'], report.roles.design_producer]) {
    assert.equal(counts.logs, 2)
    assert.equal(counts.unreadableLogs, 1)
    assert.equal(counts.unfinishedLogs, 0)
    assert.equal(counts.completedTurns, 1)
    assert.equal(counts.failedTurns, 0)
    assert.equal(counts.imageGenerations, 0)
    assert.equal(counts.failedCommands, 0)
    assert.equal(counts.mcpCompleted, 1)
    assert.deepEqual(counts.mcp, { draw: { completed: 1, failed: 0 } })
    assert.equal(counts.output, 4)
    assert.equal(counts.input, 8)
  }
})

test('尚未开始首批设计时可读取预算，拒绝类型、目录或预算无效的断点', async (t) => {
  const { root, write, state } = fixture(t, 0)
  const report = await actorUsage(root)
  assert.equal(report.remainingCalls, 12)
  assert.equal(report.observed.logs, 0)
  assert.equal(report.observed.window, null)
  write('art-state.json', { ...state, kind: 'unknown' })
  await assert.rejects(actorUsage(root), /设计断点类型或目录不匹配/)
  write('art-state.json', { ...state, root: path.dirname(root) })
  await assert.rejects(actorUsage(root), /设计断点类型或目录不匹配/)
  write('art-state.json', { ...state, totalModelCalls: 14 })
  await assert.rejects(actorUsage(root), /超出上限/)
  write('art-state.json', { ...state, totalModelCalls: -1 })
  await assert.rejects(actorUsage(root), /已用调用/)
  write('art-state.json', { ...state, maxCalls: undefined })
  await assert.rejects(actorUsage(root), /调用上限/)
})

test('用量命令标准输出只含统计 JSON，缺少目录时报错并给出用法', async (t) => {
  const { root, write } = fixture(t, 1)
  write('design/initial/work/run/macro_read.events.jsonl', turn)
  const cli = path.join(import.meta.dirname, 'usage.ts')
  const result = spawnSync(process.execPath, [cli, '--actor-dir', root], { encoding: 'utf8' })
  assert.equal(result.status, 0, result.stderr)
  assert.deepEqual(JSON.parse(result.stdout), await actorUsage(root))
  const missing = spawnSync(process.execPath, [cli], { encoding: 'utf8' })
  assert.equal(missing.status, 2)
  assert.equal(missing.stdout, '')
  assert.match(missing.stderr, /--actor-dir/)
})
