import { test, type TestContext } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { roleFixture } from './test-fixtures/roles.ts'
import { makeRectPng } from './test-fixtures/png.ts'
import { runIsolated } from './agent/request.ts'
import { buildAgentSpawnSpec } from './agent/runner.ts'
import { studioCall, submission } from './agent/studio.ts'
import { ALL_PIPELINE_ROLES, validatePipelineConfig } from './config.ts'

function setup(t: TestContext) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-studio-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  return { dir, ...roleFixture(dir) }
}

test('Codex 规则和工作室检查都在扣费前，离线执行器独立派发', async (t) => {
  const { raw, dir } = setup(t)
  const config = validatePipelineConfig(raw, dir)
  const env = ['CODEX_HOME', 'CODEX_BIN', 'NEKOS_GIMP_MCP_PYTHON', 'NEKOS_GIMP_CONSOLE']
  for (const variable of env) {
    const old = process.env[variable]
    t.after(() => {
      if (old === undefined) delete process.env[variable]
      else process.env[variable] = old
    })
  }
  process.env.CODEX_HOME = dir
  process.env.CODEX_BIN = path.join(dir, 'missing-codex')
  delete process.env.NEKOS_GIMP_MCP_PYTHON
  delete process.env.NEKOS_GIMP_CONSOLE
  fs.mkdirSync(path.join(dir, 'rules'))
  const rules = path.join(dir, 'rules', 'local.rules')
  fs.writeFileSync(rules, '\uFEFF# rule')
  let charges = 0
  const charge = () => { charges++ }
  const job = {
    roleName: 'macro_read' as const,
    roleSpec: config.roles.macro_read,
    prompt: 'test',
    logDir: dir,
  }
  await assert.rejects(runIsolated('codex', job, charge), /UTF-8 BOM/)
  fs.unlinkSync(rules)
  const workshop = {
    config, charge, role: 'design_producer' as const, images: [],
    variables: { BRIEF: 'brief', STANDARD: 'standard', FEEDBACK: 'feedback', INPUTS: 'images' },
  }
  await assert.rejects(
    studioCall({ ...workshop, folder: path.join(dir, 'live'), runner: 'codex' }),
    /NEKOS_GIMP_MCP_PYTHON/,
  )
  assert.equal(charges, 0)
  const key = 'a'.repeat(32)
  const result = { submission: key, summary: 'drawing' }
  const reply = await studioCall({
    ...workshop, folder: path.join(dir, 'offline'),
    runner: async job => {
      assert.equal(charges, 1)
      assert.equal(job.studioTimeoutSec, config.studio.timeoutSec)
      assert.equal(job.roleSpec.schemaFile.absolute, config.roles.design_producer.schemaFile.absolute)
      const folder = path.join(job.logDir, key)
      fs.mkdirSync(folder)
      fs.writeFileSync(path.join(folder, 'candidate.png'), makeRectPng(12, 16, [1, 1, 10, 15]).buf)
      fs.writeFileSync(path.join(folder, 'master.xcf'), 'gimp xcf fixture')
      return { response: JSON.stringify(result) }
    },
  })
  assert.equal(reply.summary, result.summary)
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(dir, 'offline/response.json'), 'utf8')), result)
  const invalid = path.join(dir, 'invalid')
  await assert.rejects(studioCall({
    ...workshop, folder: invalid, runner: async () => ({ response: JSON.stringify({ ...result, extra: true }) }),
  }), /design_producer.*多余字段 extra/)
  assert(!fs.existsSync(path.join(invalid, 'response.json')))
})

test('原画主笔独占隔离 GIMP 工作室与 ImageGen，所有岗位禁用 shell 和额外代理', (t) => {
  const { raw, dir } = setup(t)
  const cfg = validatePipelineConfig(raw, dir)
  const studio = { folder: path.join(dir, 'studio'), console: 'gimp', python: 'python', startup: cfg.studio.timeoutSec }
  for (const roleName of ALL_PIPELINE_ROLES) {
    const spec = cfg.roles[roleName]
    const producer = roleName === 'design_producer'
    const input = {
      roleName,
      cwd: dir,
      studio: producer ? studio : undefined,
      outMsgFile: 'out',
      attachImages: ['sample-1.png', 'sample-2.png'],
      prompt: 'example',
    }
    const { args, stdinText } = buildAgentSpawnSpec(spec, input)
    assert.equal(stdinText, input.prompt)
    for (const arg of [
      'features.image_generation=' + producer,
      'skills.bundled.enabled=false',
      '--ignore-user-config',
      '--no-subagents',
      '--ephemeral',
      'web_search="disabled"',
      producer ? 'approval_policy="on-request"' : 'approval_policy="never"',
    ]) assert(args.includes(arg), roleName + ' ' + arg)
    assert(!args.includes('--ignore-rules'))
    assert(!args.includes('--approve-for-me'))
    assert.equal(args[args.indexOf('-s') + 1], 'read-only')
    assert.equal(args[args.indexOf('--output-schema') + 1], spec.schemaFile.absolute)
    const flags = (arg: string) => args.flatMap((a, i) => (a === arg ? [args[i + 1]] : []))
    assert.deepEqual(flags('--disable'), ['shell_tool', 'unified_exec'])
    assert.deepEqual(flags('-i'), input.attachImages.map((file) => path.resolve(file)))
    assert.equal(args.includes('approvals_reviewer="auto_review"'), producer)
    assert.equal(args.some((a) => a.startsWith('mcp_servers.')), producer)
    if (producer) {
      const key = 'mcp_servers.artwork.args='
      const mcp = args.find((a) => a.startsWith(key))
      assert(mcp)
      assert.deepEqual(JSON.parse(mcp.slice(key.length)), [
        '-I', path.join(import.meta.dirname, 'adapters/studio.py'), studio.folder, studio.console, dir,
      ])
      assert(args.includes('mcp_servers.artwork.required=true'))
      assert(args.includes('mcp_servers.artwork.tool_timeout_sec=' + cfg.studio.timeoutSec))
    }
    assert.throws(() => buildAgentSpawnSpec(spec, { ...input, studio: producer ? undefined : studio }), /不匹配/)
  }
})

test('工作室只接收本次提交目录内的 PNG 和带有效文件头的 XCF', (t) => {
  const { dir, raw } = setup(t)
  const output = validatePipelineConfig(raw, dir).outputs.design_producer
  const key = 'b'.repeat(32)
  const folder = path.join(dir, key)
  const reply = { summary: 'drawing', submission: key }
  assert.throws(() => submission(dir, { ...reply, submission: '../' + key }, output), /未交付/)
  assert.throws(() => submission(dir, { ...reply, submission: null }, output), /未交付/)
  fs.mkdirSync(folder)
  const file = path.join(folder, 'candidate.png')
  const xcf = path.join(folder, 'master.xcf')
  fs.writeFileSync(file, makeRectPng(12, 16, [1, 1, 10, 15]).buf)
  fs.writeFileSync(xcf, 'gimp x')
  assert.throws(() => submission(dir, reply, output), /候选母版无效/)
  fs.writeFileSync(xcf, 'gimp xcf fixture')
  assert.throws(() => submission(dir, { ...reply, skipReview: true }, output), /design_producer.*skipReview/)
  assert.deepEqual(submission(dir, reply, output), { file, xcf, summary: reply.summary, width: 12, height: 16 })
})
