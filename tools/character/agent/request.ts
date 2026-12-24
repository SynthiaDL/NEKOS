import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { evidenceCopies } from './receipts.ts'
import { prepareCodexRole, type RoleRunner, type RoleRunnerOptions } from './runner.ts'

// A worker receives fresh copies only. Receipts and output stay outside its cwd.
export async function runIsolated(
  runner: 'codex' | RoleRunner,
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
    if (!inputs.matches()) throw new Error('工作副本被改动，任务输入发生变化')
    return result.response
  } finally {
    fs.rmSync(cwd, { recursive: true, force: true, maxRetries: 3 })
  }
}
