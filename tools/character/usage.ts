import fs from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { readEvents } from './agent/events.ts'
import { readJson } from './shared/files.ts'
import { isPlainObject, requireNonNegInt, requirePositiveInt } from './contracts/manifest-boundary.ts'

// Read the budget even if a batch has not finished sealing its evidence.
function accounting(root: string) {
  const raw = readJson(path.join(root, 'art-state.json'))
  if (!isPlainObject(raw) || raw.kind !== 'art-design' || raw.root !== root)
    throw new Error('设计断点类型或目录不匹配')
  const totalModelCalls = requireNonNegInt(raw.totalModelCalls, '已用调用')
  const maxCalls = requirePositiveInt(raw.maxCalls, '调用上限')
  if (totalModelCalls > maxCalls) throw new Error('累计岗位调用数超出上限')
  return { kind: raw.kind, totalModelCalls, maxCalls }
}

// File times describe the retained files, not billed time. In particular a
// retried role may have truncated an earlier log without resetting birthtime.
function counters() {
  return {
    logs: 0,
    completedTurns: 0,
    failedTurns: 0,
    unfinishedLogs: 0,
    unreadableLogs: 0,
    missingUsage: 0,
    uncachedInput: 0,
    cachedInput: 0,
    output: 0,
    imageGenerations: 0,
    mcpCompleted: 0,
    mcpFailed: 0,
    toolCalls: 0,
    commandExecutions: 0,
    failedCommands: 0,
    missingReceipt: 0,
    unlinkedJobs: 0,
    retryLogs: 0,
  }
}

type ToolCounts = Map<string, { completed: number; failed: number }>
async function countEvents(file: string) {
  const c = counters()
  const mcp: ToolCounts = new Map()
  c.logs++
  for await (const { type, item, usage } of readEvents(file)) {
    c.unfinishedLogs = Number(type !== 'turn.completed')
    if (type === 'turn.failed') c.failedTurns++
    if (type === 'item.completed' && isPlainObject(item)) {
      if (item.type === 'mcp_tool_call') {
        const name = typeof item.tool === 'string' ? item.tool : 'unknown'
        const key = typeof item.server === 'string' ? item.server + '/' + name : name
        const row = mcp.get(key) ?? { completed: 0, failed: 0 }
        if (item.status === 'completed') {
          c.mcpCompleted++
          row.completed++
        }
        if (item.status === 'failed') {
          c.mcpFailed++
          row.failed++
        }
        mcp.set(key, row)
      } else if (item.type === 'tool_call') {
        c.toolCalls++
        if (item.tool === 'image_generation') c.imageGenerations++
      } else if (item.type === 'command_execution') {
        c.commandExecutions++
        if (item.status === 'failed') c.failedCommands++
      }
    }
    if (type === 'turn.completed') c.completedTurns++
    else if (type !== 'turn.failed' || usage === undefined) continue
    try {
      if (!isPlainObject(usage)) throw new Error('缺少用量')
      const input = requireNonNegInt(usage.input_tokens, 'input_tokens')
      const cached = requireNonNegInt(usage.cached_input_tokens, 'cached_input_tokens')
      const output = requireNonNegInt(usage.output_tokens, 'output_tokens')
      if (cached > input) throw new Error('缓存量超出输入')
      c.uncachedInput += input - cached
      c.cachedInput += cached
      c.output += output
    } catch {
      c.missingUsage++
    }
  }
  return { c, mcp }
}

// Half-open intervals avoid counting a handoff as two concurrent jobs.
function wallTime(points: [number, number][]) {
  if (!points.length) return null
  points.sort(([a, x], [b, y]) => a - b || x - y)
  let last = points[0][0],
    active = 0,
    busy = 0,
    peak = 0,
    worker = 0
  for (const [at, change] of points) {
    if (active > 0) busy += at - last
    worker += active * (at - last)
    active += change
    peak = Math.max(peak, active)
    last = at
  }
  const start = points[0][0]
  return {
    start: new Date(start).toISOString(),
    end: new Date(last).toISOString(),
    spanMs: Math.round(last - start),
    busyMs: Math.round(busy),
    workerMs: Math.round(worker),
    peakConcurrent: peak,
  }
}

function group() {
  const counts = counters()
  const points: [number, number][] = []
  const tools: ToolCounts = new Map()
  return {
    add(row: typeof counts, stat: fs.Stats, mcp: ToolCounts) {
      for (const name of Object.keys(row) as (keyof typeof counts)[]) counts[name] += row[name]
      for (const [key, value] of mcp) {
        const aggregate = tools.get(key) ?? { completed: 0, failed: 0 }
        aggregate.completed += value.completed
        aggregate.failed += value.failed
        tools.set(key, aggregate)
      }
      if (stat.birthtimeMs > 0 && stat.birthtimeMs <= stat.mtimeMs)
        points.push([stat.birthtimeMs, 1], [stat.mtimeMs, -1])
    },
    snapshot() {
      const input = counts.uncachedInput + counts.cachedInput
      return {
        ...counts,
        input,
        cachedFraction: input ? counts.cachedInput / input : null,
        window: wallTime(points),
        mcp: Object.fromEntries(tools),
      }
    },
  }
}

export async function actorUsage(actorDir: string) {
  const root = path.resolve(actorDir)
  const { totalModelCalls, kind, maxCalls } = accounting(root)
  type Groups = Map<string, ReturnType<typeof group>>
  const groups: Groups = new Map(),
    roles: Groups = new Map(),
    candidates: Groups = new Map()
  function snapshots(map: Groups) {
    return Object.fromEntries([...map].sort(([a], [b]) => a.localeCompare(b)).map(([k, g]) => [k, g.snapshot()]))
  }
  const total = group()
  let archivedReceipts = 0,
    reusedReceipts = 0

  type Directory = { names: Set<string>; jobs: Set<string>; attempted: Set<string> }
  async function scan(work: string, folder: string, batch: string, parent?: Directory) {
    const children = fs.readdirSync(folder, { withFileTypes: true })
    const names = new Set(children.filter((e) => e.isFile()).map((e) => e.name))
    const jobs = new Set<string>()
    for (const name of names) {
      if (/^receipt\.json\.prior-\d+$/.test(name)) archivedReceipts++
      if (name !== 'paint.json' && name !== 'receipt.json') continue
      try {
        const rec = readJson(path.join(folder, name))
        if (!isPlainObject(rec)) continue
        if (typeof rec.reusedFrom === 'string') reusedReceipts++
        if (typeof rec.job === 'string') jobs.add(rec.job)
      } catch {
        // Leave damaged pointers unlinked, never infer success from CLI output.
      }
    }
    const here: Directory = { names, jobs, attempted: new Set() }
    for (const child of children) {
      if (child.isDirectory()) await scan(work, path.join(folder, child.name), batch, here)
    }
    for (const name of names) {
      if (!/(^|\.)events\.jsonl$/.test(name)) continue
      const file = path.join(folder, name)
      const studio = name === 'events.jsonl'
      const role = studio ? 'design_producer' : name.slice(0, -'.events.jsonl'.length)
      // Commit only complete scans. A malformed tail invalidates even
      // otherwise valid usage and MCP counters collected earlier in the file.
      const { c, mcp } = await countEvents(file).catch(() => ({
        c: { ...counters(), logs: 1, unreadableLogs: 1 },
        mcp: new Map() as ToolCounts,
      }))
      const dir = path.basename(folder)
      const attempt = parent && /^(job|attempt)-[a-zA-Z0-9]+$/.test(dir)
      // A grouping retry leaves its receipt next to the first log.
      if (attempt && parent.names.has(name)) {
        c.retryLogs++
        if (!parent.names.has('receipt.json')) c.missingReceipt++
      } else {
        const receipt = studio ? 'response.json' : attempt ? 'submitted.json' : 'receipt.json'
        if (!names.has(receipt)) c.missingReceipt++
        if (attempt) {
          if (!parent.jobs.has(dir)) c.unlinkedJobs++
          if (parent.attempted.has(role)) c.retryLogs++
          parent.attempted.add(role)
        }
      }
      const stat = fs.statSync(file)
      total.add(c, stat, mcp)
      function add(map: Groups, key: string) {
        if (!map.has(key)) map.set(key, group())
        map.get(key)!.add(c, stat, mcp)
      }
      add(roles, role)
      add(groups, batch)
      add(groups, batch + '/' + role)
      const [branch, candidate] = path.relative(work, folder).split(path.sep)
      if (branch === 'candidates' && candidate) add(candidates, batch + '/' + candidate)
    }
  }
  // Completed batches also contain two frozen copies of the work tree.
  const design = path.join(root, 'design')
  if (fs.lstatSync(design, { throwIfNoEntry: false })?.isDirectory()) {
    for (const batch of fs.readdirSync(design, { withFileTypes: true })) {
      if (!batch.isDirectory() || !/^(initial|(repair|explore)-[1-9]\d*)$/.test(batch.name)) continue
      const work = path.join(design, batch.name, 'work')
      if (fs.lstatSync(work, { throwIfNoEntry: false })?.isDirectory()) await scan(work, work, 'design/' + batch.name)
    }
  }
  const observed = total.snapshot()
  return {
    kind,
    checkpointCalls: totalModelCalls,
    maxCalls,
    remainingCalls: maxCalls - totalModelCalls,
    checkpointMinusLogs: totalModelCalls - observed.logs,
    archivedReceipts,
    reusedReceipts,
    observed,
    roles: snapshots(roles),
    candidates: snapshots(candidates),
    groups: snapshots(groups),
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { values } = parseArgs({ options: { 'actor-dir': { type: 'string' }, help: { type: 'boolean' } } })
  if (values.help || !values['actor-dir']) {
    const usage =
      'node tools/character/usage.ts --actor-dir <dir>\n' +
      '传入美术设计任务根目录。岗位调用预算取自根断点，按批次、岗位和候选统计工作区日志，候选仅计直接归属的用量。\n' +
      '日志没有账单金额。按文件创建和末次写入估算时间，spanMs 含空档，busyMs 合并并发，workerMs 累计各岗位时长。\n' +
      'retryLogs 只统计保留同名日志的重试，无法恢复已覆盖日志。回执只查存在性，不代表验收通过。'
    if (values.help) console.log(usage)
    else {
      console.error(usage)
      process.exitCode = 2
    }
  } else console.log(JSON.stringify(await actorUsage(values['actor-dir']), null, 2))
}
