import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import { randomUUID } from 'node:crypto'

// A Windows reader or indexer may briefly deny delete sharing. Retry
// the same atomic replace; never unlink the last committed checkpoint.
export function replaceFileAtomic(source: string, target: string) {
  for (let n = 0; ; n++) {
    try {
      fs.renameSync(source, target)
      return
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code
      if (process.platform !== 'win32' || n >= 7 || !['EPERM', 'EACCES', 'EBUSY'].includes(code ?? ''))
        throw error
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, Math.min(200, 10 * 2 ** n))
    }
  }
}

function publishJson(file: string, value: unknown, publish: (tmp: string, file: string) => void) {
  fs.mkdirSync(path.dirname(file), { recursive: true })
  const tmp = file + '.' + randomUUID() + '.tmp'
  fs.writeFileSync(tmp, JSON.stringify(value, null, 2) + '\n', { flag: 'wx' })
  try {
    publish(tmp, file)
  } finally {
    if (fs.existsSync(tmp)) fs.rmSync(tmp, { force: true })
  }
}

export function writeJsonAtomic(file: string, value: unknown) {
  publishJson(file, value, replaceFileAtomic)
}

// An already published decision or execution is immutable. Link the
// complete file exclusively so that readers can never observe partial JSON.
export function createJsonOnce(file: string, value: unknown) {
  publishJson(file, value, fs.linkSync)
}

export function readJson(file: string): unknown {
  if (!fs.lstatSync(file).isFile()) throw new Error('不是普通文件 ' + file)
  return JSON.parse(fs.readFileSync(file, 'utf8'))
}
export function files(dir: string): string[] {
  if (!fs.lstatSync(dir).isDirectory()) throw new Error('设计目录无效 ' + dir)
  const list: string[] = []
  function walk(folder: string) {
    for (const item of fs.readdirSync(folder, { withFileTypes: true })) {
      const full = path.join(folder, item.name)
      if (item.isDirectory()) walk(full)
      else if (item.isFile()) list.push(path.relative(dir, full).split(path.sep).join('/'))
      else throw new Error('设计目录禁止链接或特殊文件 ' + full)
    }
  }
  walk(dir)
  return list.sort()
}

export function sameFile(a: string, b: string) {
  let left: number | undefined
  let right: number | undefined
  try {
    const original = fs.lstatSync(a)
    const copy = fs.lstatSync(b)
    if (!original.isFile() || !copy.isFile() || original.size !== copy.size) return false
    left = fs.openSync(a, 'r')
    right = fs.openSync(b, 'r')
    // The source and frozen images can each be tens of megabytes.
    const chunk = Math.min(original.size, 256 * 1024)
    const first = Buffer.allocUnsafe(chunk)
    const second = Buffer.allocUnsafe(chunk)
    for (let offset = 0; offset < original.size; offset += chunk) {
      const n = Math.min(chunk, original.size - offset)
      if (
        fs.readSync(left, first, 0, n, offset) !== n ||
        fs.readSync(right, second, 0, n, offset) !== n ||
        !first.subarray(0, n).equals(second.subarray(0, n))
      )
        return false
    }
    return fs.fstatSync(left).size === original.size && fs.fstatSync(right).size === copy.size
  } catch {
    return false
  } finally {
    if (left !== undefined) fs.closeSync(left)
    if (right !== undefined) fs.closeSync(right)
  }
}

export function sameTree(dir: string, copy: string) {
  try {
    const paths = files(dir)
    return (
      isDeepStrictEqual(paths, files(copy)) &&
      paths.every((name) => sameFile(path.join(dir, name), path.join(copy, name)))
    )
  } catch {
    return false
  }
}

// The caller verifies the complete result, including any generated files.
export function copyTreeContents(dir: string, copy: string) {
  const paths = files(dir)
  fs.mkdirSync(copy, { recursive: true })
  for (const rel of paths) {
    const dest = path.join(copy, rel)
    fs.mkdirSync(path.dirname(dest), { recursive: true })
    fs.copyFileSync(path.join(dir, rel), dest, fs.constants.COPYFILE_EXCL)
  }
}

export function copyTree(dir: string, copy: string) {
  copyTreeContents(dir, copy)
  if (!sameTree(dir, copy)) throw new Error('复制期间文件变化，请重新预检')
}
