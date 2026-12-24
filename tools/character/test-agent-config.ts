import test, { type TestContext } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { renderPromptTemplate, type AgentName } from './config.ts'
import { checkCodexRuleEncoding } from './agent/runner.ts'
import { roleFixture } from './test-fixtures/roles.ts'
import { boardAgent } from './board/codex.ts'
import { artist } from './board/paint.ts'

function setup(t: TestContext) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'board-config-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  return dir
}

test('工作台交付的讨论、试画和生成岗位各自绑定提示词和闭合输出协议', () => {
  const reply = boardAgent()
  const trial = artist('trial')
  const generation = artist('generate')
  assert.match(fs.readFileSync(generation.spec.promptFile.absolute, 'utf8'), /transparent_background\s*=\s*true/)
  assert.equal(new Set([reply, trial, generation].map(r => r.spec.promptFile.absolute)).size, 3)
  for (const { spec, output } of [reply, trial, generation]) {
    assert.equal(spec.mode, 'agent')
    assert.equal(spec.backend, 'codex')
    assert.equal(spec.sandbox, 'read-only')
    assert.equal(spec.imageGeneration, spec === generation.spec)
    assert.equal(spec.allowSystemSkills, false)
    const schema = JSON.parse(fs.readFileSync(spec.schemaFile.absolute, 'utf8'))
    assert.deepEqual(output.readSchema(), schema)
    assert.equal(schema.additionalProperties, false)
    assert.deepEqual(schema.required.sort(), Object.keys(schema.properties).sort())
  }
  const mark = { image: 'v1', left: 1, top: 3, width: 5, height: 4 }
  const response = { text: 'answer', marks: [mark] }
  assert.equal(reply.output.decode(response), response)
  assert.throws(() => reply.output.decode({ ...response, marks: [{ ...mark, left: '1' }] }), /marks.*left.*integer/)
  for (const { output } of [trial, generation]) {
    const result = { submission: 'a'.repeat(32), summary: 'done' }
    assert.equal(output.decode(result), result)
    assert(!Object.hasOwn(result, 'approved'))
    assert.throws(() => output.decode({ ...result, approved: true }), /多余字段 approved/)
    assert.throws(() => output.decode(response), /缺少字段/)
    assert.throws(() => reply.output.decode(result), /缺少字段/)
  }
})

test('单岗配置拒绝越权、未知字段、异常超时、缺失协议和不完整的提示词', t => {
  const dir = setup(t)
  const reject = (name: AgentName, field: string, value: unknown, reason: RegExp) => {
    const { raw, load } = roleFixture(dir, name)
    assert(Object.hasOwn(raw, field))
    assert.throws(() => load({ ...raw, [field]: value }), reason)
  }
  reject('board_reply', 'sandbox', 'workspace-write', /board_reply.sandbox.*read-only/)
  reject('board_trial', 'imageGeneration', true, /board_trial.imageGeneration/)
  reject('board_generate', 'imageGeneration', false, /board_generate.imageGeneration/)
  reject('board_reply', 'allowSystemSkills', true, /board_reply.*allowSystemSkills/)
  reject('board_trial', 'mode', 'command', /board_trial.*禁止直接执行命令/)
  reject('board_reply', 'backend', 'unknown', /board_reply.backend.*codex/)
  reject('board_generate', 'timeoutSec', 2147484, /timeoutSec.*计时器/)
  const { raw, load } = roleFixture(dir, 'board_reply')
  const { schemaFile, ...missing } = raw
  assert(schemaFile)
  assert.throws(() => load(missing), /board_reply.schemaFile/)
  assert(!Object.hasOwn(raw, 'extra'))
  assert.throws(() => load({ ...raw, extra: 'field' }), /未知字段.*extra/)
  fs.writeFileSync(path.join(dir, raw.promptFile), 'incomplete')
  assert.throws(() => load(), /board_reply.*未使用/)
})

test('独立岗严格编译本地协议，禁止开放对象、隐式转换及校验后替换', t => {
  const dir = setup(t)
  const { raw, load } = roleFixture(dir, 'board_reply')
  const file = path.join(dir, raw.schemaFile)
  const original = {
    type: 'object', required: ['marks'], additionalProperties: false,
    properties: { marks: { type: 'array', items: {
      type: 'object', required: ['x'], additionalProperties: false, properties: { x: { type: 'integer' } },
    } } },
  }
  const check = (mutate: (schema: typeof original) => void, reason: RegExp) => {
    const schema = structuredClone(original)
    mutate(schema)
    fs.writeFileSync(file, JSON.stringify(schema))
    assert.throws(() => load(), reason)
  }
  fs.writeFileSync(file, '[]')
  assert.throws(() => load(), /board_reply.schemaFile.*对象/)
  check(s => { s.properties.marks.items.properties.x.type = 'invalid' }, /board_reply.*schema.*type/)
  check(s => { s.properties.marks.items.required.pop() }, /marks.items.*required/)
  check(s => { s.properties.marks.items.additionalProperties = true }, /marks.items.*额外字段/)
  check(s => { s.additionalProperties = true }, /额外字段/)
  assert(!Object.hasOwn(original, '$async'))
  check(s => { Object.assign(s, { $async: true }) }, /同步对象/)
  assert(!Object.hasOwn(original, 'invalidKeyword'))
  check(s => { Object.assign(s, { invalidKeyword: true }) }, /invalidKeyword/)
  fs.writeFileSync(file, JSON.stringify(original))
  const { output } = load()
  const missing = { marks: [{}] }
  assert.throws(() => output.decode(missing), /缺少字段 x/)
  assert(!Object.hasOwn(missing.marks[0], 'x'))
  assert.throws(() => output.decode({ marks: [{ x: '12' }] }), /marks.*x.*integer/)
  const reply = { marks: [{ x: 12 }] }
  assert.equal(output.decode(reply), reply)
  fs.writeFileSync(file, JSON.stringify({ ...original, title: 'updated' }))
  assert.throws(() => output.readSchema(), /board_reply.*已变化/)
})

test('指令拒绝多余和缺失的占位符，插入的数据不会被再次替换', () => {
  assert.equal(renderPromptTemplate('Hello {{A}} and {{B}}', { A: '{{B}}', B: '2' }), 'Hello {{B}} and 2')
  assert.throws(() => renderPromptTemplate('Hello {{A}}', {}), /缺少必需占位符/)
  assert.throws(() => renderPromptTemplate('Hello {{A}}', { A: '1', EXTRA: '2' }), /未使用的多余占位符/)
})

test('Codex 岗位在启动前拒绝带 BOM 的规则，修正文件后可继续', (t) => {
  const dir = setup(t)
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
