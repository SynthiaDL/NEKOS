import fs from 'node:fs'
import path from 'node:path'
import { isPlainObject, requirePositiveInt } from '../contracts/manifest-boundary.ts'
import { createJsonOnce, readJson } from '../shared/files.ts'

// Observe the last invocation *before* reading the checkpoint. Two readers
// of the same generation may prepare a plan, but only one can publish its
// successor. Never recycle a generation, even after a crash or cancellation.
export function nextExecution(root: string) {
  const dir = path.join(root, 'runs')
  if (!fs.lstatSync(dir, { throwIfNoEntry: false })?.isDirectory()) throw new Error('缺少设计任务执行记录')
  const last = fs.readdirSync(dir).reduce((n, name) => {
    const match = /^([1-9]\d*)\.json$/.exec(name)
    return match ? Math.max(n, Number(match[1])) : n
  }, 0)
  if (!last || !Number.isSafeInteger(last + 1)) throw new Error('设计执行序号无效')
  const record = readJson(path.join(dir, last + '.json'))
  if (!isPlainObject(record) || record.sequence !== last) throw new Error('设计任务执行记录无效')
  if (!fs.lstatSync(path.join(dir, last + '.finished'), { throwIfNoEntry: false })?.isFile()) {
    const pid = requirePositiveInt(record.pid, '执行进程')
    try {
      process.kill(pid, 0)
    } catch (error) {
      // Only a confirmed exit permits recovery. A slow producer or a
      // permission error must never allow another process to take over.
      if ((error as NodeJS.ErrnoException).code === 'ESRCH') return last + 1
      throw error
    }
    throw new Error('设计任务正在运行，进程 ' + pid)
  }
  return last + 1
}

export function startExecution(root: string, sequence: number) {
  const dir = path.join(root, 'runs')
  const record = { sequence, pid: process.pid, startedAt: new Date().toISOString() }
  try {
    createJsonOnce(path.join(dir, sequence + '.json'), record)
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'EEXIST')
      throw new Error('设计任务已由另一进程推进，请重新读取断点')
    throw error
  }
  // Do not replace the start record. A concurrent Windows reader may
  // still have it open when this invocation finishes.
  const end = path.join(dir, sequence + '.finished')
  return () => fs.writeFileSync(end, new Date().toISOString(), { flag: 'wx' })
}
