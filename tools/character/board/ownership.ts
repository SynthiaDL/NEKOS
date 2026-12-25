import fs from 'node:fs'
import path from 'node:path'
import { randomUUID } from 'node:crypto'

// The OS owns this lease, including crash recovery. Keep the same file across
// runs. No schema, story database or mutable PID / timeout record is involved.
export async function claimDirectory(root: string) {
  if (!fs.existsSync(path.join(root,'library.json'))) throw Error('工作台未初始化')
  const { DatabaseSync } = await import('node:sqlite')
  const file = path.join(fs.realpathSync(root), '.workbench.lock')
  const entry = fs.lstatSync(file, { throwIfNoEntry: false })
  if (entry && (!entry.isFile() || entry.nlink !== 1 || entry.size !== 0))
    throw Error('工作台占用文件异常，请检查目录')
  const lease = new DatabaseSync(file)
  try {
    lease.exec('BEGIN EXCLUSIVE')
    return () => lease.close()
  } catch (error) {
    lease.close()
    if (error instanceof Error && 'errcode' in error && error.errcode === 5)
      throw new DirectoryBusy('工作台目录正在使用中，请先停止该目录的服务或等待写入完成。')
    throw error
  }
}

export class DirectoryBusy extends Error {}

// Only the active document receives its write token. A challenge identifies
// the page being displaced, so an old confirmation cannot evict a newer one.
export function pageOwner() {
  let active: { token: string; challenge: string } | undefined
  return {
    claim(replace?: string) {
      if (active && replace !== active.challenge) return { challenge: active.challenge }
      active = { token: randomUUID(), challenge: randomUUID() }
      return { token: active.token }
    },
    holds(token: string | undefined) {
      return !!active && active.token === token
    },
    challenge: () => active?.challenge,
    release(token: string | undefined) {
      if (active && active.token === token) active = undefined
    },
  }
}
