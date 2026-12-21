import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import assert from 'node:assert/strict'
import test from 'node:test'
import type { Defect } from './contracts/manifest.ts'
import { buildGateVerdict } from './review/verdict.ts'
import { applyPartition, groupObservations, type ObservationBatch } from './review/group.ts'
import { readJson, writeJsonAtomic } from './shared/files.ts'
import { validatePipelineConfig } from './config.ts'
import { roleFixture } from './test-fixtures/roles.ts'
import type { AgentContext } from './agent/tasks.ts'
import { requirementProjection } from './review/requirements.ts'

const observation = (id: string, trigger: string): Defect => ({
  id,
  source: 'test',
  domain: 'art',
  trigger,
  reproduced: true,
  title: 'issue ' + id,
  rootCauseId: 'same-text',
  evidence: [{ kind: 'note', text: 'evidence ' + id }],
  acceptance: 'check ' + id,
})
const batch: ObservationBatch = {
  frames: ['wave'],
  rows: ['one', 'two', 'three'].map((k) => observation(k, 'wave')),
}
const merged = {
  clusters: [
    { members: [1, 3], reason: 'same contact' },
    { members: [2], reason: null },
  ],
}
test('不能按英文名称合并或漏验，不同样本及未确证项不得互相销账', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'partition-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  const output = validatePipelineConfig(roleFixture(dir).raw, dir).outputs.design_group
  const partition = (b: ObservationBatch, raw: unknown) => applyPartition(b, raw, 'host', output)
  const result = partition(batch, merged)
  assert.deepEqual(
    result.map((d) => d.rootCauseId),
    ['host-1', 'host-2', 'host-1'],
  )
  for (const members of [[1, 1, 2], [1, 2, 4], [1, 2], []]) {
    assert.throws(
      () => partition(batch, { clusters: [{ members, reason: 'fault' }] }),
      /重复|未知|遗漏|空/,
    )
  }
  assert.throws(() => partition(batch, { clusters: [{ members: [1, 2, 3], reason: null }] }), /同源/)
  for (const cluster of [{ members: [2] }, { members: [2], reason: 42 }, { members: [2], reason: null, extra: true }]) {
    assert.throws(() => partition(batch, { clusters: [merged.clusters[0], cluster] }), /design_group.*clusters\/1.*(reason|extra)/)
  }
  const rows = [batch.rows[0], batch.rows[1], observation('three', 'rest')]
  assert.throws(() => partition({ frames: ['wave', 'rest'], rows }, merged), /不同格/)
  assert.throws(() => partition({ ...batch, rows }, merged), /样本绑定/)
  assert.throws(() => partition({ ...batch, frames: ['wave', 'wave'] }, merged), /样本绑定/)
  assert.throws(
    () =>
      partition({ ...batch, rows: batch.rows.map((v, i) => ({ ...v, reproduced: !!i })) }, merged),
    /状态/,
  )
})

test('跨格或确证状态相异时直接分组，零调用也保存逐项覆盖凭据并复验', async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'singleton-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  const ctx: AgentContext = {
    budget: { totalModelCalls: 1, maxCalls: 1 },
    config: validatePipelineConfig(roleFixture(dir).raw, dir),
    save() {}, emit() {}, roleRunner: async () => assert.fail('无可合并的观察'),
  }
  const unique = {
    frames: ['x', 'y'],
    rows: [observation('a', 'x'), observation('b', 'y'), { ...observation('c', 'x'), reproduced: false }],
  }
  const result = await groupObservations(ctx, dir, [unique])
  assert.equal(new Set(result.map((d) => d.rootCauseId)).size, 3)
  assert.deepEqual(result.map((d) => d.id), ['a', 'b', 'c'])
  assert.deepEqual(await groupObservations(ctx, dir, [unique]), result)
  const file = path.join(dir, 'design-group/group-0/receipt.json')
  const rec = JSON.parse(fs.readFileSync(file, 'utf8'))
  rec.reply.clusters[0].reason = 1
  writeJsonAtomic(file, rec)
  await assert.rejects(groupObservations(ctx, dir, [unique]), /design_group.*clusters\/0\/reason/)
  rec.reply.clusters[0].reason = null
  rec.reply.clusters.pop()
  writeJsonAtomic(file, rec)
  await assert.rejects(groupObservations(ctx, dir, [unique]), /遗漏/)
  assert.equal(ctx.budget.totalModelCalls, 1)
})
test('同一份归并请求只派一次，同名模型根因不能合并不同故障，条件和原始观察均可追溯', async (t) => {
  const base = fs.mkdtempSync(path.join(os.tmpdir(), 'semantic-'))
  t.after(() => fs.rmSync(base, { recursive: true, force: true }))
  const { configPath } = roleFixture(base)
  const config = validatePipelineConfig(readJson(configPath), base)
  const role = 'design_group'
  const dir = path.join(base, role)
  let calls = 0
  const ctx: AgentContext = {
    budget: { totalModelCalls: 0, maxCalls: 5 },
    config,
    save() {},
    emit() {},
    roleRunner: async ({ roleName }: { roleName: string }) => {
      assert.equal(roleName, role)
      calls++
      return { response: JSON.stringify(merged) }
    },
  }
  const groups = await groupObservations(ctx, dir, [batch])
  assert.deepEqual(await groupObservations(ctx, dir, [batch]), groups)
  assert.equal(calls, 1)
  const verdict = buildGateVerdict({
    gate: 'Art Design', round: 1, actorName: 'test', coverage: 'full', evidenceBaseDir: dir,
    budget: { repairs: 0, maxRepairs: 1, explored: 0, maxExplorations: 0 },
    previous: undefined, defects: groups, preferences: [],
  })
  const { requirements: projection } = requirementProjection([verdict])
  assert.equal(projection.open.length, 2)
  assert.deepEqual(
    projection.open[0].checks.map((c) => c.acceptance),
    ['check one', 'check three'],
  )
  const receipt = path.join(dir, 'design-group/group-0/receipt.json')
  const rec = JSON.parse(fs.readFileSync(receipt, 'utf8'))
  rec.reply.clusters[0].members.push(2)
  writeJsonAtomic(receipt, rec)
  await assert.rejects(groupObservations(ctx, dir, [batch]), /重复/)
})
