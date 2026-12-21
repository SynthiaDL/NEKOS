import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import type { RoleName } from '../config.ts'
import { evidenceCopies } from './receipts.ts'
import { charge, type AgentContext } from './tasks.ts'
import { prepareCodexRole, type RoleRunnerOptions } from './runner.ts'

// A worker receives fresh copies only. Receipts and output stay outside its cwd.
export async function runIsolated(
  runner: AgentContext['roleRunner'],
  { attachImages = [], ...request }: Omit<RoleRunnerOptions, 'cwd'>,
  reserve: () => void,
) {
  request.signal?.throwIfAborted()
  const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'nekos-agent-'))
  try {
    const inputs = evidenceCopies(attachImages, cwd)
    inputs.prepare()
    const job = { ...request, cwd, attachImages: inputs.copies }
    const dispatch = runner === 'codex' ? prepareCodexRole(job) : () => runner(job)
    request.signal?.throwIfAborted()
    reserve()
    const result = await dispatch()
    if (!inputs.matches()) throw new Error('审校图像被改动，任务输入发生变化')
    return result.response
  } finally {
    fs.rmSync(cwd, { recursive: true, force: true, maxRetries: 3 })
  }
}

export async function requestJson(
  ctx: AgentContext,
  roleName: Exclude<RoleName, 'design_producer'>,
  logDir: string,
  prompt: string,
  attachImages?: string[],
): Promise<unknown> {
  fs.mkdirSync(logDir, { recursive: true })
  if (fs.existsSync(path.join(logDir, roleName + '.events.jsonl')))
    logDir = fs.mkdtempSync(path.join(logDir, 'attempt-'))
  const response = await runIsolated(ctx.roleRunner, {
    roleName, roleSpec: ctx.config.roles[roleName], prompt,
    logDir, attachImages, signal: ctx.signal,
  }, () => {
    ctx.emit(roleName + ' · ' + (ctx.budget.totalModelCalls + 1) + '/' + ctx.budget.maxCalls)
    charge(ctx)
  })
  return JSON.parse(response)
}
