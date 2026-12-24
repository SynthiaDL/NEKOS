import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import test, { type TestContext } from 'node:test'
import { readCodexTurn } from './agent/events.ts'
import type { AgentName } from './config.ts'

function fixture(t: TestContext) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'actor-events-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  const file = path.join(dir, 'events.jsonl')
  return (log: string, output = 'answer\n', role: AgentName = 'board_reply') => {
    fs.writeFileSync(file, log)
    return readCodexTurn(file, output, role)
  }
}

const started = { type: 'thread.started', thread_id: 'one' }
const begin = { type: 'turn.started' }
const message = { type: 'item.completed', item: { type: 'agent_message', text: 'answer' } }
const completed = { type: 'turn.completed' }
const asLog = (...events: object[]) => events.map((e) => JSON.stringify(e)).join('\n')

test('岗位回执逐项核对执行权限，未授权工具即使只有启动事件也拒绝', async (t) => {
  const read = fixture(t)
  const check = (role: AgentName, ...events: object[]) =>
    read(asLog(started, begin, ...events, message, completed), 'answer', role)
  const event = (type: string, tool: string, server?: string) => [
    { type: 'item.started', item: { type, tool, server } },
    { type: 'item.completed', item: { type, tool, server } },
  ]
  const mcp = event('mcp_tool_call', 'gimp_status', 'artwork')
  const image = event('tool_call', 'image_generation')
  const exec = event('tool_call', 'exec')
  await check('board_generate', ...exec, ...mcp, ...image)
  await assert.rejects(
    check('board_generate', { type: 'item.started', item: { type: ['reasoning'] } }),
    /岗位回执无效/,
  )
  await check('board_trial', ...exec, ...mcp)
  for (const tool of ['generated_images', 'open_candidate']) {
    const lookup = event('mcp_tool_call', tool, 'artwork')
    await check('board_generate', ...lookup)
    await assert.rejects(check('board_trial', ...lookup), /非授权事件/)
  }
  await assert.rejects(check('board_trial', ...image), /非授权事件/)
  for (const role of ['board_reply', 'board_trial', 'board_generate'] as const) {
    await check(role, { type: 'item.started', item: { type: 'agent_message' } })
    await assert.rejects(check(role, event('command_execution', 'exec')[0]), /非授权事件/)
    await assert.rejects(check(role, ...event('mcp_tool_call', 'gimp_status', 'other')), /非授权事件/)
    if (role === 'board_reply')
      for (const events of [mcp, image, exec]) await assert.rejects(check(role, ...events), /非授权事件/)
  }
})

test('Codex 回执必须完整，失败或缺少结束事件时不接受已有回复', async (t) => {
  const read = fixture(t)
  const turn = (...events: object[]) => read(asLog(...events))
  assert.equal((await turn(started, begin, message, completed)).response, 'answer')
  await assert.rejects(turn(started, begin, message), /turn.completed/)
  await assert.rejects(turn(started, message, completed), /turn.started/)
  await assert.rejects(turn(started, begin, message, { type: 'turn.failed' }, completed), /Codex 执行失败/)
  await assert.rejects(turn(started, begin, completed), /正文为空/)
  await assert.rejects(turn({ type: 'thread.started' }, begin, message, completed), /thread.started/)
  await assert.rejects(turn(started, begin, message, { ...started, thread_id: 'two' }, completed), /多个线程/)
  await assert.rejects(turn(started, begin, message, { ...completed, thread_id: 'two' }), /多个线程/)
  await assert.rejects(turn(started, begin, message, completed, completed), /多个回合/)
  await assert.rejects(turn(started, begin, message, begin, completed), /多个回合/)
  const log = asLog(started, begin, message, completed)
  await assert.rejects(read(log, ''), /正文为空/)
  await assert.rejects(read(log, 'different'), /正文不一致/)
})

test('回执逐行验证权限和末尾完整性，跨缓冲区的 UTF-8 正文只保留最终答复', async (t) => {
  const read = fixture(t)
  const answer = '原画🎨'.repeat(160000)
  const final = { ...message, item: { type: 'agent_message', text: answer } }
  const log = '\uFEFF' + asLog(started, begin, message, final, completed).replaceAll('\n', '\r\n')
  assert.deepEqual(await read(log, answer), { response: answer })
  await assert.rejects(read(log + '\n{', answer), /第 6 行 JSON 无效/)
  await assert.rejects(read(asLog(started, begin) + '\n[]'), /代理事件必须是对象/)
  await assert.rejects(read('\uFEFF\r\n'), /代理回执为空/)
  const unauthorized = { type: 'item.started', item: { type: 'command_execution' } }
  // A decoder that read the entire file first would report the damaged tail instead.
  await assert.rejects(read(asLog(started, begin, unauthorized, final) + '\n{'), /非授权事件/)
})
