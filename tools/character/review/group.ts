import { requestJson } from '../agent/request.ts'
import fs from 'node:fs'
import path from 'node:path'
import { randomUUID } from 'node:crypto'
import { isDeepStrictEqual as equal } from 'node:util'
import { readJson, writeJsonAtomic } from '../shared/files.ts'
import { isPlainObject, requireNonEmptyString as text } from '../contracts/manifest-boundary.ts'
import { promptOf } from '../config.ts'
import type { AgentContext } from '../agent/tasks.ts'
import type { Defect } from '../contracts/manifest.ts'
import type { RoleOutput } from '../contracts/output.ts'
import { parallel } from '../shared/scheduler.ts'

export interface ObservationBatch {
  frames: string[]
  rows: Defect[]
}
function evidence(batch: ObservationBatch) {
  const observations = batch.rows.map((d, i) => ({
    n: i + 1,
    cell: d.trigger,
    observation: d.title,
    acceptance: d.acceptance,
    notes: d.evidence.flatMap((e) => (e.kind === 'note' ? [e.text] : [])),
  }))
  return { frames: batch.frames, observations }
}

export function applyPartition(batch: ObservationBatch, reply: unknown, namespace: string, output: RoleOutput) {
  const frames = new Set(batch.frames)
  if (
    frames.size !== batch.frames.length ||
    batch.rows.some((d) => !frames.has(d.trigger)) ||
    new Set(batch.rows.map((d) => d.id)).size !== batch.rows.length
  )
    throw new Error('观察编号或样本绑定不完整')
  const raw = output.decode(reply)
  if (!Array.isArray(raw.clusters)) throw new Error('缺少归并结果')
  if (!/^[a-zA-Z0-9-]+$/.test(namespace)) throw new Error('缺少归并批次标识')
  const roots = new Map<number, string>()
  for (const item of raw.clusters) {
    if (!isPlainObject(item) || !Array.isArray(item.members) || !item.members.length) throw new Error('空缺陷组')
    if (item.members.length > 1 || item.reason !== null) text(item.reason, '同源证据')
    const cells = new Set<string>()
    const key = namespace + '-' + Math.min(...item.members)
    const reproduced = new Set<boolean>()
    for (const n of item.members) {
      if (!Number.isSafeInteger(n) || n < 1 || n > batch.rows.length || roots.has(n))
        throw new Error('重复或未知观察 ' + n)
      const observation = batch.rows[n - 1]
      cells.add(text(observation.trigger, '归并样本'))
      reproduced.add(observation.reproduced)
      roots.set(n, key)
    }
    if (cells.size > 1 || reproduced.size > 1) throw new Error('不同格或确证状态的观察不能共用验收编号')
  }
  if (roots.size !== batch.rows.length)
    throw new Error('遗漏观察 ' + batch.rows.map((_, i) => i + 1).filter((n) => !roots.has(n)))
  return batch.rows.map((d, i) => ({ ...d, rootCauseId: roots.get(i + 1)! }))
}
function target(dir: string, i: number) {
  return path.join(dir, 'design-group', 'group-' + i, 'receipt.json')
}

// Exactly the same two constraints as applyPartition. If no two observations
// can legally share a cluster there is no semantic choice to delegate.
function onlySingletons(batch: ObservationBatch) {
  const seen = new Map<string, Set<boolean>>()
  for (const row of batch.rows) {
    const cell = text(row.trigger, '归并样本')
    const states = seen.get(cell) ?? new Set<boolean>()
    if (states.has(row.reproduced)) return false
    states.add(row.reproduced)
    seen.set(cell, states)
  }
  return true
}
function verifyBatch(batch: ObservationBatch, raw: unknown, output: RoleOutput) {
  if (
    !isPlainObject(raw) ||
    !isPlainObject(raw.input) ||
    !equal(raw.input.evidence, evidence(batch)) ||
    !equal(
      raw.input.ids,
      batch.rows.map((d) => d.id),
    ) ||
    typeof raw.namespace !== 'string'
  )
    throw new Error('归并依据已变动')
  return applyPartition(batch, raw.reply, raw.namespace, output)
}
function verifyGrouping(dir: string, batches: ObservationBatch[], output: RoleOutput) {
  const rows = batches.flatMap((b, i) => verifyBatch(b, readJson(target(dir, i)), output))
  if (!equal(rows, readJson(path.join(dir, 'design-group', 'observations.json'))))
    throw new Error('归并结果与回执不符')
  return rows
}

export async function groupObservations(ctx: AgentContext, dir: string, batches: ObservationBatch[]) {
  const roleSpec = ctx.config.roles.design_group
  const output = ctx.config.outputs.design_group
  const schema = output.readSchema()
  const accepted: Defect[][] = []
  await parallel(
    batches.map((b, i) => ({ b, i })),
    ctx.config.budget.concurrency,
    async ({ b, i }) => {
      const payload = evidence(b)
      const prompt = promptOf(roleSpec, {
        SAMPLES: JSON.stringify(payload.frames),
        OBSERVATIONS: JSON.stringify(payload.observations),
      })
      const input = { roleSpec, prompt, schema, evidence: payload, ids: b.rows.map((d) => d.id) }
      const file = target(dir, i)
      if (fs.existsSync(file)) {
        const old = readJson(file)
        if (isPlainObject(old) && equal(old.input, input)) {
          accepted[i] = verifyBatch(b, old, output)
          return
        }
        fs.renameSync(file, file + '.prior-' + Date.now())
      }
      let reply: unknown
      if (onlySingletons(b)) reply = { clusters: b.rows.map((_, j) => ({ members: [j + 1], reason: null })) }
      else {
        ctx.emit('独立归并 ' + (i + 1) + '/' + batches.length + ' · ' + b.rows.length + ' 条观察')
        reply = await requestJson(ctx, 'design_group', path.dirname(file), prompt)
      }
      const proof = { input, namespace: randomUUID(), reply }
      accepted[i] = verifyBatch(b, proof, output)
      writeJsonAtomic(file, proof)
    },
  )
  writeJsonAtomic(path.join(dir, 'design-group', 'observations.json'), accepted.flat())
  const result = verifyGrouping(dir, batches, output)
  ctx.emit('语义归并 ' + result.length + ' 条观察 → ' + new Set(result.map((d) => d.rootCauseId)).size + ' 项')
  return result
}
