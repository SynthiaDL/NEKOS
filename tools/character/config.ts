import fs from 'node:fs'
import path from 'node:path'
import { outputCompiler, type RoleOutput } from './contracts/output.ts'
import {
  isPlainObject,
  requireNonEmptyString as reqStr,
  requirePositiveInt as reqPosInt,
  requireBoolean as reqBool,
  resolveSafeRelativePath,
  type ResolvedPath,
} from './contracts/manifest-boundary.ts'

const HERE = import.meta.dirname
export const DEFAULT_CONFIG_PATH = path.join(HERE, 'pipeline-config.json')

// Structural vocabulary shared by startup checks and offline fixture builders.
export const promptFields = {
  design_producer: ['BRIEF', 'STANDARD', 'FEEDBACK', 'INPUTS'],
  macro_plan: ['BRIEF', 'STANDARD', 'COUNT'],
  macro_read: [],
  macro_pick: ['BRIEF', 'STANDARD', 'OPTIONS'],
  micro_game: ['STANDARD', 'BRIEF', 'VIEWS'],
  micro_inspect: ['STANDARD', 'BRIEF', 'VIEWS'],
  micro_identity: ['STANDARD', 'BRIEF', 'VIEWS'],
  micro_compare: ['STANDARD', 'BRIEF', 'GOALS', 'VIEWS'],
  micro_cross: ['STANDARD', 'SAMPLES'],
  design_group: ['SAMPLES', 'OBSERVATIONS'],
  production_plan: ['BRIEF', 'GOALS', 'LIMITS'],
  design_choice: ['BRIEF', 'STANDARD', 'VIEWS'],
  design_history: ['PREVIOUS', 'CURRENT', 'VIEWS'],
} as const

export type RoleName = keyof typeof promptFields
export const ALL_PIPELINE_ROLES = Object.freeze(Object.keys(promptFields) as RoleName[])
export type PipelineConfig = ReturnType<typeof validatePipelineConfig>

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

export function validatePipelineConfig(raw: unknown, configDir = HERE) {
  if (!isPlainObject(raw) || raw.schemaVersion !== 5) throw new TypeError('pipeline-config.json 版本无效')
  only(raw, ['schemaVersion', 'budget', 'roles', 'studio'], 'config')
  if (!isPlainObject(raw.studio)) throw new Error('缺少 GIMP 工作室配置 studio')
  only(raw.studio, ['timeoutSec'], 'studio')
  const studio = { timeoutSec: timeout(raw.studio.timeoutSec, 'studio.timeoutSec') }
  if (!isPlainObject(raw.budget)) throw new TypeError('缺少显式 budget 配置')
  only(raw.budget, ['maxTotalModelCalls', 'concurrency'], 'budget')
  const budget = {
    maxTotalModelCalls: reqPosInt(raw.budget.maxTotalModelCalls, 'budget.maxTotalModelCalls'),
    concurrency: reqPosInt(raw.budget.concurrency, 'budget.concurrency'),
  }
  if (budget.concurrency > 8) throw new RangeError('budget.concurrency 不能超过 8')
  if (!isPlainObject(raw.roles)) throw new Error('缺少显式 roles 配置')
  only(raw.roles, ALL_PIPELINE_ROLES, 'roles')
  const input = raw.roles
  const compile = outputCompiler()
  const outputs = {} as Record<RoleName, RoleOutput>
  function role(name: RoleName): AgentSpec {
    const p = 'roles.' + name
    const r = input[name]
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
    if (imageGeneration !== (name === 'design_producer'))
      throw new Error(p + '.imageGeneration 原画主笔必须启用，其他岗位必须禁用')
    const allowSystemSkills = reqBool(r.allowSystemSkills, p + '.allowSystemSkills')
    if (allowSystemSkills) throw new Error(p + ' 必须禁用 allowSystemSkills')
    const promptFile = resolveSafeRelativePath(configDir, r.promptFile, p + '.promptFile', {
      allowedExtensions: ['.txt', '.md'],
    })
    const schemaFile = resolveSafeRelativePath(configDir, r.schemaFile, p + '.schemaFile', {
      allowedExtensions: ['.json'],
    })
    outputs[name] = compile(name, schemaFile)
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
    promptOf(spec, Object.fromEntries(promptFields[name].map((key) => [key, key])))
    return spec
  }
  const roles = Object.fromEntries(
    ALL_PIPELINE_ROLES.map((name) => [name, role(name)]),
  ) as Record<RoleName, AgentSpec>
  return { schemaVersion: raw.schemaVersion, studio, budget, roles, outputs }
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
