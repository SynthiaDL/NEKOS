import { spawn, spawnSync, type ChildProcess } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'

interface ProcessOptions {
  command: string
  args: string[]
  cwd: string
  stdinText: string
  eventsFile: string
  stderrFile: string
  timeoutSec: number
  signal?: AbortSignal
}

function killTree(proc: ChildProcess) {
  if (!proc.pid || proc.exitCode !== null || proc.signalCode !== null) return
  if (process.platform === 'win32') {
    const exe = path.join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'taskkill.exe')
    const result = spawnSync(exe, ['/PID', String(proc.pid), '/T', '/F'], {
      windowsHide: true,
      stdio: 'ignore',
      timeout: 5000,
    })
    if (result.status === 0) return
  } else {
    try {
      process.kill(-proc.pid, 'SIGKILL')
      return
    } catch {
      /* parent may already have exited */
    }
  }
  proc.kill('SIGKILL')
}

// ChildProcess emits both error and close for ENOENT. Close our copies of the
// log descriptors only once, immediately after spawn duplicates them.
function startProcess({ command, args, cwd, eventsFile, stderrFile }: ProcessOptions) {
  const out = fs.openSync(eventsFile, 'w')
  try {
    const err = fs.openSync(stderrFile, 'w')
    try {
      return spawn(command, args, {
        cwd,
        windowsHide: true,
        detached: process.platform !== 'win32',
        stdio: ['pipe', out, err],
      })
    } finally {
      fs.closeSync(err)
    }
  } finally {
    fs.closeSync(out)
  }
}

export async function runProcess(opts: ProcessOptions): Promise<{ code: number | null }> {
  const { timeoutSec, signal, stdinText, command } = opts
  if (!Number.isSafeInteger(timeoutSec) || timeoutSec <= 0 || timeoutSec * 1000 > 2_147_483_647) {
    throw new RangeError('timeoutSec 必须是有效的正整数秒数')
  }
  signal?.throwIfAborted()
  const proc = startProcess(opts)
  let failure: Error | undefined
  const stop = (error: Error) => {
    if (failure) return
    failure = error
    killTree(proc)
  }
  const cancel = () => stop(new Error('子进程已取消'))
  const timer = setTimeout(() => stop(new Error(`子进程超时 (${timeoutSec}s): ${command}`)), timeoutSec * 1000)
  signal?.addEventListener('abort', cancel, { once: true })
  try {
    return await new Promise((resolve, reject) => {
      proc.once('error', (error) => {
        failure ??= error
      })
      proc.once('close', (code) => {
        if (failure) reject(failure)
        else resolve({ code })
      })
      proc.stdin?.once('error', stop)
      proc.stdin?.end(stdinText)
    })
  } finally {
    clearTimeout(timer)
    signal?.removeEventListener('abort', cancel)
  }
}
