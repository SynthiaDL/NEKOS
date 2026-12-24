import assert from 'node:assert/strict'
import { open } from 'node:fs/promises'
import { agentTools, type AgentName } from '../config.ts'
import { isPlainObject } from '../contracts/manifest-boundary.ts'

// Tool results may contain large image payloads. Retain only the current
// JSONL record and close the file even when a consumer rejects an event.
async function* readEvents(file: string) {
  const handle = await open(file)
  try {
    let lineNumber = 0
    let seen = false
    for await (const raw of handle.readLines()) {
      lineNumber++
      const line = lineNumber === 1 ? raw.replace(/^\uFEFF/, '') : raw
      if (!line) continue
      let event: unknown
      try {
        event = JSON.parse(line)
      } catch (cause) {
        throw new Error(`第 ${lineNumber} 行 JSON 无效`, { cause })
      }
      assert(isPlainObject(event), '代理事件必须是对象')
      seen = true
      yield event
    }
    if (!seen) throw new Error('代理回执为空')
  } finally {
    await handle.close()
  }
}

function roleItem(role: AgentName, item: unknown) {
  if (!isPlainObject(item) || typeof item.type !== 'string') throw new Error(role + ' 岗位回执无效')
  if (['agent_message', 'reasoning', 'todo_list'].includes(item.type)) return item
  const tools = agentTools(role)
  if (tools.studio) {
    if (item.type === 'mcp_tool_call' && item.server === 'artwork' &&
        (tools.imageGeneration || (item.tool !== 'open_candidate' && item.tool !== 'generated_images'))) return item
    // Codex records its JS dispatcher around MCP calls separately from shell command_execution.
    if (
      item.type === 'tool_call' &&
      typeof item.tool === 'string' &&
      (['exec', 'wait', 'view_image'].includes(item.tool) || (tools.imageGeneration && item.tool === 'image_generation'))
    )
      return item
  }
  throw new Error(role + ' 出现非授权事件 ' + item.type + ' ' + String(item.tool))
}

export async function readCodexTurn(file: string, outMsgText: string, role: AgentName) {
  let thread: string | undefined
  let phase: 'opening' | 'active' | 'complete' = 'opening'
  let response: string | undefined
  const opened:string[]=[]
  let calls=0
  for await (const ev of readEvents(file)) {
    if (thread === undefined) {
      assert(
        ev.type === 'thread.started' && typeof ev.thread_id === 'string' && ev.thread_id.trim(),
        '缺少有效的 thread.started 事件',
      )
      thread = ev.thread_id
      continue
    }
    if (ev.type === 'turn.failed') throw new Error('Codex 执行失败')
    if (ev.type === 'thread.started' || ('thread_id' in ev && ev.thread_id !== thread))
      throw new Error('Codex 回执包含多个线程')
    if (phase === 'opening') {
      assert(ev.type === 'turn.started', '缺少 turn.started 事件')
      phase = 'active'
      continue
    }
    if (phase === 'complete' || ev.type === 'turn.started') throw new Error('Codex 回执包含多个回合')
    if (ev.type === 'turn.completed') phase = 'complete'
    if (ev.type !== 'item.completed' && ev.type !== 'item.started') continue
    const item = roleItem(role, ev.item)
    if (role==='board_generate' && ev.type==='item.completed') {
      if (item.type==='tool_call' && item.tool==='image_generation') calls++
      if (item.type==='mcp_tool_call' && item.tool==='open_candidate' && item.status==='completed' &&
          !item.error && isPlainObject(item.arguments) && typeof item.arguments.filename==='string')
        opened.push(item.arguments.filename)
    }
    if (ev.type === 'item.completed' && item.type === 'agent_message') {
      assert(typeof item.text === 'string', 'Codex 返回正文无效')
      response = item.text.trim()
    }
  }
  assert(phase === 'complete', '末尾事件不是 turn.completed')
  const output = outMsgText.trim()
  assert(response && output, 'Codex 返回正文为空')
  assert(response === output, 'Codex 事件和输出文件的正文不一致')
  return role==='board_generate' && thread ? {response,generation:{thread,calls,opened}} : {response}
}
