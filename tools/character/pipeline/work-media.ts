import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import { files, readJson, sameFile } from '../shared/files.ts'
import type { Portfolio } from './batches.ts'
import { fileAt, type Flow } from './flow.ts'

// Work is also the source of usage logs and portable comparison pages.
// Only retire individual media files backed by both independent archives.
function duplicateSize(file: string, evidence: string, sealed: string) {
  const stat = fs.lstatSync(file, { bigint: true })
  if (!stat.isFile() || stat.nlink !== 1n) return
  for (const copy of [evidence, sealed]) {
    const saved = fs.lstatSync(copy, { bigint: true, throwIfNoEntry: false })
    if (!saved?.isFile() || saved.nlink !== 1n || saved.size !== stat.size) return
  }
  // portfolio already compared the two full trees byte for byte. Check the
  // remaining side against the verified evidence, without a third pair scan.
  if (!sameFile(file, evidence)) return
  const now = fs.lstatSync(file, { bigint: true })
  if (now.isFile() && now.dev === stat.dev && now.ino === stat.ino && now.ctimeNs === stat.ctimeNs)
    return Number(now.size)
}

export function workMedia(flow: Flow, verified: Portfolio, mode: 'preview' | 'resume' | 'commit') {
  const result = { paths: [] as string[], bytes: 0, retained: [] as string[] }
  if (!flow.batches.length || flow.status === 'ready' || verified.approved) return result
  const root = flow.root
  if (!equal(readJson(fileAt(root)), flow) || verified.archives.length !== flow.batches.length)
    throw new Error('回收工作副本前设计断点已变化')
  const physical = fs.realpathSync.native(root)
  const relative = (file: string) => path.relative(root, file).split(path.sep).join('/')
  const local = (file: string) => {
    const rel = path.relative(root, file)
    return rel.startsWith('design' + path.sep) && path.relative(physical, fs.realpathSync.native(file)) === rel
  }
  const archives = mode === 'commit' ? verified.archives.slice(-1) : verified.archives
  for (const { work, evidence, sealed } of archives) {
    let names: string[]
    try {
      if (!fs.existsSync(work)) continue
      if (![work, evidence, sealed].every(local)) {
        result.retained.push(relative(work))
        continue
      }
      names = files(work)
    } catch {
      // Unreadable folders, links or special files cannot be reclaimed.
      result.retained.push(relative(work))
      continue
    }
    for (const name of names) {
      if (!/\.(png|xcf)$/i.test(name) || /^choices\/[^/]+\/images\//.test(name)) continue
      const file = path.join(work, name)
      try {
        const bytes = duplicateSize(file, path.join(evidence, name), path.join(sealed, name))
        if (bytes === undefined || !local(file)) {
          result.retained.push(relative(file))
          continue
        }
        if (mode !== 'preview') fs.unlinkSync(file)
        result.paths.push(relative(file))
        result.bytes += bytes
      } catch {
        // A busy file is safe to leave for the next writable resume.
        result.retained.push(relative(file))
      }
    }
  }
  return result
}
