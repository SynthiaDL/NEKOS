import fs from 'node:fs'
import path from 'node:path'

export interface ResolvedPath {
  relative: string
  absolute: string
}
export interface CanvasSize {
  width: number
  height: number
}
export interface Preference {
  id: string
  domain: string
  summary: string
  reason: string
}

export const ACTOR_ID_RE = /^[a-z][a-z0-9-]+$/

export function isPlainObject(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === 'object' && !Array.isArray(v)
}

export function requireNonEmptyString(v: unknown, field: string) {
  if (typeof v !== 'string' || !v.trim()) {
    throw new TypeError(`字段 ${field} 必须是非空字符串`)
  }
  return v.trim()
}

export function requirePositiveInt(v: unknown, field: string) {
  if (typeof v !== 'number' || !Number.isSafeInteger(v) || v <= 0) {
    throw new TypeError(`字段 ${field} 必须是正整数`)
  }
  return v
}

export function requireNonNegInt(v: unknown, field: string) {
  if (typeof v !== 'number' || !Number.isSafeInteger(v) || v < 0) {
    throw new TypeError(`字段 ${field} 必须是非负整数`)
  }
  return v
}

export function requireBoolean(v: unknown, field: string) {
  if (typeof v !== 'boolean') {
    throw new TypeError(`字段 ${field} 必须是布尔值`)
  }
  return v
}

export function resolveSafeRelativePath(
  baseDir: string,
  relPath: unknown,
  field: string,
  { allowedExtensions }: { allowedExtensions?: readonly string[] } = {},
): ResolvedPath {
  const s = requireNonEmptyString(relPath, field)
  if (s.includes('\0') || s.includes('\\') || s.startsWith('/') || /^[a-zA-Z]:/.test(s)) {
    throw new TypeError(`字段 ${field} 必须使用安全的相对 POSIX 路径: ${s}`)
  }
  const segments = s.split('/')
  if (segments.some((seg) => seg === '' || seg === '.' || seg === '..')) {
    throw new TypeError(`字段 ${field} 禁止空段或越界路径段: ${s}`)
  }
  if (allowedExtensions) {
    const ext = path.extname(s).toLowerCase()
    if (!allowedExtensions.includes(ext)) {
      throw new TypeError(`字段 ${field} 仅允许扩展名 ${allowedExtensions.join('/')}: ${s}`)
    }
  }
  const absBase = path.resolve(baseDir)
  const abs = path.resolve(absBase, ...segments)
  const relBack = path.relative(absBase, abs)
  if (relBack.startsWith('..') || path.isAbsolute(relBack)) {
    throw new TypeError(`字段 ${field} 路径逃逸出基目录: ${s}`)
  }
  let stat
  try {
    stat = fs.lstatSync(abs)
  } catch (error) {
    if (error instanceof Error && 'code' in error && error.code !== 'ENOENT' && error.code !== 'ENOTDIR')
      throw error
    throw new Error(`字段 ${field} 指向的文件不存在: ${s}`)
  }
  if (stat.isSymbolicLink() || !stat.isFile()) {
    throw new Error(`字段 ${field} 必须是普通文件且禁止符号链接: ${s}`)
  }
  const realBase = fs.realpathSync(absBase)
  const realAbs = fs.realpathSync(abs)
  const realRel = path.relative(realBase, realAbs)
  if (realRel.startsWith('..') || path.isAbsolute(realRel)) {
    throw new Error(`字段 ${field} 真实路径逃逸出基目录: ${s}`)
  }
  return { relative: s, absolute: abs }
}

export function validateRect(rect: unknown, canvas: CanvasSize, field: string) {
  if (!isPlainObject(rect)) throw new TypeError(`字段 ${field} 必须是矩形对象`)
  const left = requireNonNegInt(rect.left, `${field}.left`)
  const top = requireNonNegInt(rect.top, `${field}.top`)
  const width = requirePositiveInt(rect.width, `${field}.width`)
  const height = requirePositiveInt(rect.height, `${field}.height`)
  if (left + width > canvas.width || top + height > canvas.height) {
    throw new RangeError(`字段 ${field} 超出画布范围 (${canvas.width}x${canvas.height})`)
  }
  return { left, top, width, height }
}

export function validatePreferences(notes: unknown): Preference[] {
  const field = 'preferences'
  if (!Array.isArray(notes)) throw new TypeError(`字段 ${field} 必须是数组`)
  const seen = new Set()
  return notes.map((item, idx) => {
    const p = `${field}[${idx}]`
    if (!isPlainObject(item)) throw new TypeError(`${p} 必须是对象`)
    const id = requireNonEmptyString(item.id, `${p}.id`)
    if (seen.has(id)) throw new Error(`${p}.id 重复: ${id}`)
    seen.add(id)
    for (const key of Object.keys(item)) {
      if (!['id', 'domain', 'summary', 'reason'].includes(key)) throw new Error(p + ' 未知偏好字段 ' + key)
    }
    const domain = requireNonEmptyString(item.domain, `${p}.domain`)
    const summary = requireNonEmptyString(item.summary, `${p}.summary`)
    const reason = requireNonEmptyString(item.reason, `${p}.reason`)
    return { id, domain, summary, reason }
  })
}
