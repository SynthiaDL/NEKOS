import fs from 'node:fs'
import type { outputCompiler } from './contracts/output.ts'
import {
  isPlainObject,
  requireNonEmptyString as reqStr,
  requirePositiveInt as reqPosInt,
  requireBoolean as reqBool,
  resolveSafeRelativePath,
  type ResolvedPath,
} from './contracts/manifest-boundary.ts'

export type ArtRole = 'board_trial' | 'board_generate'
export type AgentName = 'board_reply' | ArtRole

export function agentTools(name: AgentName) {
  switch (name) {
    case 'board_reply': return { studio: false, imageGeneration: false }
    case 'board_trial': return { studio: true, imageGeneration: false }
    case 'board_generate': return { studio: true, imageGeneration: true }
    default: throw new Error('未知工作台岗位')
  }
}

const efforts = ['none', 'low', 'medium', 'high', 'xhigh', 'max'] as const
export interface AgentSpec {
  mode: 'agent'
  backend: 'codex'
  model: string
  effort: (typeof efforts)[number]
  sandbox: 'read-only'
  imageGeneration: boolean
  allowSystemSkills: false
  timeoutSec: number
  promptFile: ResolvedPath
  schemaFile: ResolvedPath
}

function only(obj: Record<string, unknown>, keys: readonly string[], label: string) {
  for (const k of Object.keys(obj)) if (!keys.includes(k)) throw new Error(`${label} 包含未知字段: ${k}`)
}

function timeout(value: unknown, field: string) {
  const seconds = reqPosInt(value, field)
  if (seconds > 2147483) throw new RangeError(field + ' 超出计时器范围')
  return seconds
}

const PLACEHOLDER_RE = /\{\{([A-Z0-9_]+)\}\}/g

export function readAgentSpec(
  name: AgentName, r: unknown, configDir: string, fields: readonly string[],
  compile: ReturnType<typeof outputCompiler>,
) {
  const p = 'roles.' + name
  if (!isPlainObject(r)) throw new TypeError('缺少必需岗位 ' + name)
  if (r.mode !== 'agent') throw new Error(p + ' 仅支持独立 agent，禁止直接执行命令')
  only(
    r,
    [
      'mode',
      'backend',
      'model',
      'effort',
      'sandbox',
      'imageGeneration',
      'allowSystemSkills',
      'timeoutSec',
      'promptFile',
      'schemaFile',
    ],
    p,
  )
  if (r.backend !== 'codex') throw new Error(p + '.backend 仅支持 codex')
  if (r.sandbox !== 'read-only') throw new Error(p + '.sandbox 必须使用 read-only')
  const model = reqStr(r.model, p + '.model')
  const effort = efforts.find((value) => value === r.effort)
  if (!effort) throw new Error(p + '.effort 不支持: ' + String(r.effort))
  const timeoutSec = timeout(r.timeoutSec, p + '.timeoutSec')
  const imageGeneration = reqBool(r.imageGeneration, p + '.imageGeneration')
  if (imageGeneration !== agentTools(name).imageGeneration)
    throw new Error(p + '.imageGeneration 与岗位权限不匹配')
  const allowSystemSkills = reqBool(r.allowSystemSkills, p + '.allowSystemSkills')
  if (allowSystemSkills) throw new Error(p + ' 必须禁用 allowSystemSkills')
  const promptFile = resolveSafeRelativePath(configDir, r.promptFile, p + '.promptFile', {
    allowedExtensions: ['.txt', '.md'],
  })
  const schemaFile = resolveSafeRelativePath(configDir, r.schemaFile, p + '.schemaFile', {
    allowedExtensions: ['.json'],
  })
  const output = compile(name, schemaFile)
  const spec: AgentSpec = {
    mode: r.mode,
    backend: r.backend,
    model,
    effort,
    sandbox: r.sandbox,
    imageGeneration,
    allowSystemSkills,
    timeoutSec,
    promptFile,
    schemaFile,
  }
  promptOf(spec, Object.fromEntries(fields.map((key) => [key, key])))
  return { spec, output }
}

export function renderPromptTemplate(templateText: string, vars: Record<string, string>, label = 'prompt') {
  const usedKeys = new Set()
  const rendered = String(templateText).replace(PLACEHOLDER_RE, (_, key) => {
    if (!Object.hasOwn(vars, key)) {
      throw new Error(`模板 ${label} 缺少必需占位符变量: {{${key}}}`)
    }
    usedKeys.add(key)
    return String(vars[key])
  })
  for (const key of Object.keys(vars)) {
    if (!usedKeys.has(key)) {
      throw new Error(`模板 ${label} 收到未使用的多余占位符键: ${key}`)
    }
  }
  // Inserted reports can themselves contain literal braces. They are data.
  return rendered
}

export function promptOf(spec: AgentSpec, vars: Record<string, string>) {
  const tpl = fs.readFileSync(spec.promptFile.absolute, 'utf8')
  return renderPromptTemplate(reqStr(tpl, spec.promptFile.relative), vars, spec.promptFile.relative)
}
