import test, { type TestContext } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  DEFAULT_CONFIG_PATH, ALL_PIPELINE_ROLES, validatePipelineConfig, renderPromptTemplate, type RoleName,
} from './config.ts'
import { checkCodexRuleEncoding } from './agent/runner.ts'
import { drawingObservations, roleFixture } from './test-fixtures/roles.ts'

function setup(t: TestContext) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-config-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  return { dir, ...roleFixture(dir) }
}

test('交付配置显式绑定每个设计岗位，只有原画主笔可生图', () => {
  const raw = JSON.parse(fs.readFileSync(DEFAULT_CONFIG_PATH, 'utf8'))
  const checked = validatePipelineConfig(raw, path.dirname(DEFAULT_CONFIG_PATH))
  assert.deepEqual(Object.keys(raw.roles).sort(), [...ALL_PIPELINE_ROLES].sort())
  for (const role of ALL_PIPELINE_ROLES) {
    const spec = checked.roles[role]
    assert.equal(spec.mode, 'agent')
    assert.equal(spec.backend, 'codex')
    assert.equal(spec.model, raw.roles[role].model)
    assert.equal(spec.effort, raw.roles[role].effort)
    assert.equal(spec.sandbox, 'read-only')
    assert.equal(spec.imageGeneration, role === 'design_producer')
    assert.equal(spec.allowSystemSkills, false)
    assert.equal(spec.schemaFile.relative, raw.roles[role].schemaFile)
    const schema = JSON.parse(fs.readFileSync(spec.schemaFile.absolute, 'utf8'))
    assert.equal(schema.additionalProperties, false, role)
    assert.deepEqual(schema.required.sort(), Object.keys(schema.properties).sort(), role)
  }
})

test('交付协议逐岗接受对应回复，拒绝未知字段、嵌套类型错误及未声明的枚举值', () => {
  const raw = JSON.parse(fs.readFileSync(DEFAULT_CONFIG_PATH, 'utf8'))
  const { outputs } = validatePipelineConfig(raw, path.dirname(DEFAULT_CONFIG_PATH))
  const proof = { evidence: 'covered', requirement: 'visible', exclusion: 'not shadow' }
  const issue = { ...proof, title: 'cup', acceptance: 'rim visible' }
  const review = {
    completed: true, checked: ['stand_blue'], summary: 'read', preferences: [],
    findings: [{ ...issue, cell: 'stand_blue', condition: 'desktop', scope: 'micro' }],
  }
  const replies = {
    design_producer: { submission: 'b'.repeat(32), summary: 'ok' },
    macro_plan: { plans: [{
      direction: 'offer', camera: 'thigh',
      staging: { balance: 'steady', actorLeft: 'cup', actorRight: 'free', contact: 'grip', readability: 'clear' },
    }] },
    macro_read: { completed: true, action: 'offer', staging: 'one cup', mobile: 'visible' },
    macro_pick: { completed: true, summary: 'ok', preserve: [], defects: [{ ...issue, trigger: 'desktop' }] },
    micro_game: review,
    micro_cross: review,
    micro_identity: review,
    micro_inspect: { ...review, ...drawingObservations },
    micro_compare: { completed: true, decision: 'regressed', evidence: 'cup missing', regressions: [proof] },
    design_group: { clusters: [{ members: [1], reason: null }] },
    design_history: {
      completed: true, summary: 'seen before',
      findings: [{ current: 'C1', previous: null, origin: 'previously_visible', evidence: 'both' }],
      omissions: [{ previous: 'R1', status: 'resolved', evidence: 'fixed' }],
    },
    design_choice: { completed: true, choice: 'A', motion: 'pose', style: 'ink', expression: 'smile', reason: 'clear' },
    production_plan: { completed: true, jobs: [{
      cell: 'stand_blue', goal: 'cup', roots: ['D1'], scope: 'local',
      regions: [{ left: 1, top: 2, width: 3, height: 4 }],
    }] },
  } satisfies Record<RoleName, object>
  for (const role of ALL_PIPELINE_ROLES) {
    const reply = replies[role]
    assert.equal(outputs[role].decode(reply), reply)
    assert.throws(() => outputs[role].decode({ ...reply, extra: false }), /多余字段 extra/)
  }
  const cluster = replies.design_group.clusters[0]
  assert.throws(
    () => outputs.design_group.decode({ clusters: [{ ...cluster, members: ['1'] }] }),
    /design_group.*clusters\/0\/members\/0.*integer/,
  )
  assert.throws(() => outputs.design_choice.decode({ ...replies.design_choice, choice: 'X' }), /design_choice.*choice/)
})

test('正式和离线规划协议允许一格多区域、整稿与拒绝派工，拒收旧任务编号和依赖字段', (t) => {
  const { raw, dir } = setup(t)
  const shipped = JSON.parse(fs.readFileSync(DEFAULT_CONFIG_PATH, 'utf8'))
  const local = validatePipelineConfig(raw, dir).outputs.production_plan
  const production = validatePipelineConfig(shipped, path.dirname(DEFAULT_CONFIG_PATH)).outputs.production_plan
  const job = {
    cell: 'stand_blue', roots: ['D1', 'D2'], goal: 'correct hand and tail', scope: 'local',
    regions: [{ left: 1, top: 3, width: 5, height: 4 }, { left: 10, top: 18, width: 8, height: 9 }],
  }
  const plan = { completed: true, jobs: [job, { cell: 'wave_blue', roots: [], goal: 'pose', scope: 'whole', regions: [] }] }
  const declined = { completed: false, jobs: [] }
  for (const output of [production, local]) {
    assert.equal(output.decode(plan), plan)
    assert.equal(output.decode(declined), declined)
    for (const [field, value] of [['id', 'old'], ['dependsOn', []]] as const) {
      assert(!Object.hasOwn(job, field))
      assert.throws(
        () => output.decode({ ...plan, jobs: [{ ...job, [field]: value }] }),
        new RegExp('production_plan.*jobs/0.*多余字段 ' + field),
      )
    }
    assert.throws(() => output.decode({ ...plan, jobs: [{ ...job, scope: 'other' }] }), /production_plan.*scope/)
  }
})

test('启动时拒绝旧配置、未知字段、缺失岗位和不完整的模板', (t) => {
  const { raw, dir } = setup(t)
  validatePipelineConfig(raw, dir)
  assert.throws(() => validatePipelineConfig({ ...raw, schemaVersion: raw.schemaVersion - 1 }, dir), /版本无效/)
  const { micro_inspect, ...otherRoles } = raw.roles
  assert(micro_inspect)
  assert.throws(() => validatePipelineConfig({ ...raw, roles: otherRoles }, dir), /缺少必需岗位 micro_inspect/)
  assert(!Object.hasOwn(raw.roles, 'extra'))
  const roles = { ...raw.roles, extra: micro_inspect }
  assert.throws(() => validatePipelineConfig({ ...raw, roles }, dir), /roles 包含未知字段.*extra/)
  assert(!Object.hasOwn(raw.budget, 'repairLimits'))
  const budget = { ...raw.budget, repairLimits: 3 }
  assert.throws(() => validatePipelineConfig({ ...raw, budget }, dir), /budget 包含未知字段.*repairLimits/)
  assert.throws(() => validatePipelineConfig({ ...raw, studio: { timeoutSec: 2147484 } }, dir), /studio.timeoutSec/)
  assert(!Object.hasOwn(raw, 'schemas'))
  assert.throws(() => validatePipelineConfig({ ...raw, schemas: {} }, dir), /未知字段.*schemas/)
  const { schemaFile, ...missingSchema } = micro_inspect
  assert(schemaFile)
  assert.throws(
    () => validatePipelineConfig({ ...raw, roles: { ...raw.roles, micro_inspect: missingSchema } }, dir),
    /micro_inspect.schemaFile/,
  )
  const invalidRole = { ...micro_inspect, schemaFile: 'bad.json' }
  const invalid = { ...raw, roles: { ...raw.roles, micro_inspect: invalidRole } }
  fs.writeFileSync(path.join(dir, invalidRole.schemaFile), '[]')
  assert.throws(() => validatePipelineConfig(invalid, dir), /micro_inspect.schemaFile.*对象/)
  fs.writeFileSync(path.join(dir, micro_inspect.promptFile), 'incomplete')
  assert.throws(() => validatePipelineConfig(raw, dir), /micro_inspect.*未使用/)
})

test('启动时拒绝越权岗位、直接命令和不支持的后端', (t) => {
  const { raw, dir } = setup(t)
  const reject = (role: string, field: string, value: unknown, failure: RegExp) => {
    const config = structuredClone(raw)
    assert(Object.hasOwn(config.roles[role], field))
    config.roles[role] = { ...config.roles[role], [field]: value }
    assert.throws(() => validatePipelineConfig(config, dir), failure)
  }
  reject('macro_read', 'sandbox', 'workspace-write', /macro_read.sandbox.*read-only/)
  reject('design_producer', 'sandbox', 'danger-full-access', /design_producer.sandbox.*read-only/)
  reject('design_producer', 'imageGeneration', false, /design_producer.imageGeneration/)
  reject('micro_inspect', 'imageGeneration', true, /micro_inspect.imageGeneration/)
  reject('production_plan', 'allowSystemSkills', true, /production_plan.*allowSystemSkills/)
  reject('design_group', 'mode', 'command', /design_group.*禁止直接执行命令/)
  reject('design_history', 'backend', 'unknown', /design_history.backend.*codex/)
})

test('启动时严格编译每个本地协议，拒绝无效类型、宽松嵌套、异步或开放对象', (t) => {
  const { raw, dir } = setup(t)
  const file = path.join(dir, raw.roles.design_group.schemaFile)
  const original = JSON.parse(fs.readFileSync(file, 'utf8'))
  const check = (mutate: (schema: typeof original) => void, reason: RegExp) => {
    const schema = structuredClone(original)
    mutate(schema)
    fs.writeFileSync(file, JSON.stringify(schema))
    assert.throws(() => validatePipelineConfig(raw, dir), reason)
  }
  check(s => { s.properties.clusters.items.properties.members.items.type = 'invalid' }, /design_group.*schema.*type/)
  check(s => { s.properties.clusters.items.required.pop() }, /design_group.*clusters.items.*required/)
  check(s => { s.properties.clusters.items.additionalProperties = true }, /design_group.*clusters.items.*额外字段/)
  check(s => { s.additionalProperties = true }, /design_group.*额外字段/)
  assert(!Object.hasOwn(original, '$async'))
  check(s => { s.$async = true }, /design_group.*同步对象/)
  assert(!Object.hasOwn(original, 'invalidKeyword'))
  check(s => { s.invalidKeyword = true }, /design_group.*invalidKeyword/)
  fs.writeFileSync(file, JSON.stringify(original))
  const { outputs } = validatePipelineConfig(raw, dir)
  const missing = { clusters: [{ members: [1] }] }
  assert.throws(() => outputs.design_group.decode(missing), /缺少字段 reason/)
  assert(!Object.hasOwn(missing.clusters[0], 'reason'))
  const reply = { clusters: [{ members: [1], reason: null }] }
  assert.equal(outputs.design_group.decode(reply), reply)
  fs.writeFileSync(file, JSON.stringify({ ...original, title: 'updated' }))
  assert.throws(() => outputs.design_group.readSchema(), /design_group.*已变化/)
})

test('指令拒绝多余和缺失的占位符，插入的数据不会被再次替换', () => {
  assert.equal(renderPromptTemplate('Hello {{A}} and {{B}}', { A: '{{B}}', B: '2' }), 'Hello {{B}} and 2')
  assert.throws(() => renderPromptTemplate('Hello {{A}}', {}), /缺少必需占位符/)
  assert.throws(() => renderPromptTemplate('Hello {{A}}', { A: '1', EXTRA: '2' }), /未使用的多余占位符/)
})

test('Codex 岗位在启动前拒绝带 BOM 的规则，修正文件后可继续', (t) => {
  const { dir } = setup(t)
  const home = process.env.CODEX_HOME
  t.after(() => {
    if (home === undefined) delete process.env.CODEX_HOME
    else process.env.CODEX_HOME = home
  })
  process.env.CODEX_HOME = dir
  fs.mkdirSync(path.join(dir, 'rules'))
  const file = path.join(dir, 'rules', 'default.rules')
  fs.writeFileSync(file, '\ufeff# test')
  assert.throws(() => checkCodexRuleEncoding(), /UTF-8 BOM/)
  fs.writeFileSync(file, '# test')
  checkCodexRuleEncoding()
})
