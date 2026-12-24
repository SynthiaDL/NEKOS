import fs from 'node:fs'
import { homedir } from 'node:os'
import path from 'node:path'
import { agentTools, type AgentSpec, type AgentName } from '../config.ts'
import { runProcess } from '../shared/process.ts'
import { readCodexTurn } from './events.ts'
import { collectGenerations } from './generations.ts'

interface StudioOptions {
  python: string
  console: string
  folder: string
  startup: number
}

interface AgentInput {
  roleName: AgentName
  cwd: string
  prompt: string
  attachImages?: string[]
}

export interface RoleRunnerOptions extends AgentInput {
  studioTimeoutSec?: number
  roleSpec: AgentSpec
  logDir: string
  signal?: AbortSignal
}

export type RoleRunner = (options: RoleRunnerOptions) => Promise<{ response: string }>

function executable(variable: string, description: string) {
  const file = process.env[variable]
  if (!file || !path.isAbsolute(file) || !fs.statSync(file, { throwIfNoEntry: false })?.isFile())
    throw new Error('请将 ' + variable + ' 设置为' + description + '的绝对路径')
  return file
}

export function studioBinaries() {
  return {
    python: executable('NEKOS_GIMP_MCP_PYTHON', '装有 gimp-mcp 的 Python '),
    console: executable('NEKOS_GIMP_CONSOLE', 'GIMP 控制台程序'),
  }
}

function codexCommand() {
  if (process.env.CODEX_BIN) return process.env.CODEX_BIN
  if (process.platform === 'win32' && process.env.LOCALAPPDATA) {
    const winDefault = path.join(process.env.LOCALAPPDATA, 'Programs', 'OpenAI', 'Codex', 'bin', 'codex.exe')
    if (fs.existsSync(winDefault)) return winDefault
  }
  return 'codex'
}

// Codex parses user rules before opening a thread. Only inspect the prefix:
// rule contents must stay local and the workbench must never rewrite or skip them.
export function checkCodexRuleEncoding() {
  const home = process.env.CODEX_HOME || path.join(homedir(), '.codex')
  const dir = path.join(home, 'rules')
  if (!fs.statSync(dir, { throwIfNoEntry: false })) return
  const prefix = Buffer.alloc(3)
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith('.rules')) continue
    const file = path.join(dir, entry.name)
    const fd = fs.openSync(file, 'r')
    try {
      if (fs.readSync(fd, prefix) === 3 && prefix.toString('hex') === 'efbbbf') {
        throw new Error(
          `Codex 规则文件 ${file} 含 UTF-8 BOM。请另存为无 BOM 的 UTF-8 后重试。本次未启动岗位。`,
        )
      }
    } finally {
      fs.closeSync(fd)
    }
  }
}

export function buildAgentSpawnSpec(
  roleSpec: AgentSpec,
  { roleName, cwd, prompt, outMsgFile, attachImages = [], studio }:
    AgentInput & { outMsgFile: string; studio?: StudioOptions },
) {
  const tools = agentTools(roleName)
  if (
    tools.studio !== !!studio ||
    roleSpec.backend !== 'codex' ||
    roleSpec.sandbox !== 'read-only' ||
    roleSpec.imageGeneration !== tools.imageGeneration ||
    roleSpec.allowSystemSkills
  )
    throw new Error('岗位与工作室权限不匹配')
  const args = [
    'exec',
    '-m',
    roleSpec.model,
    '-c',
    `model_reasoning_effort="${roleSpec.effort}"`,
    '-c',
    'web_search="disabled"',
    '-c',
    `features.image_generation=${roleSpec.imageGeneration}`,
    '-c',
    'skills.bundled.enabled=false',
    '-s',
    roleSpec.sandbox,
    '--skip-git-repo-check',
    '--ephemeral',
    '--ignore-user-config',
    '--no-subagents',
    '--disable',
    'shell_tool',
    '--disable',
    'unified_exec',
  ]
  if (studio) {
    const home = process.env.CODEX_HOME || path.join(homedir(), '.codex')
    for (const [k, v] of Object.entries({
      command: studio.python,
      args: ['-I', path.join(import.meta.dirname, '../adapters/studio.py'), studio.folder, studio.console, cwd,
        ...(tools.imageGeneration ? [] : ['--paint-only'])],
      startup_timeout_sec: studio.startup,
      tool_timeout_sec: studio.startup,
      required: true,
      'env.NEKOS_GENERATIONS': path.join(home, 'generated_images'),
      'env.PYTHONUTF8': '1',
    })) {
      args.push('-c', 'mcp_servers.artwork.' + k + '=' + JSON.stringify(v))
    }
    args.push('-c', 'approval_policy="on-request"', '-c', 'approvals_reviewer="auto_review"')
  } else {
    args.push('-c', 'approval_policy="never"')
  }
  args.push('-C', cwd)
  for (const imgPath of attachImages) args.push('-i', path.resolve(imgPath))
  args.push('--output-schema', roleSpec.schemaFile.absolute, '--json', '-o', outMsgFile, '-')
  return { command: codexCommand(), args, stdinText: prompt }
}

// Validate the local environment and build the entire invocation before the
// host reserves a call. Only the returned function may start the subprocess.
export function prepareCodexRole({ roleSpec, logDir, signal, studioTimeoutSec, ...input }: RoleRunnerOptions) {
  const { cwd, roleName, prompt } = input
  checkCodexRuleEncoding()
  if (!prompt.trim()) throw new Error(roleName + ' 提示词不能为空')
  const studio = studioTimeoutSec === undefined ? undefined : {
    folder: logDir,
    ...studioBinaries(),
    startup: studioTimeoutSec,
  }
  fs.mkdirSync(logDir, { recursive: true })
  const eventsFile = studio
    ? path.join(studio.folder, 'events.jsonl')
    : path.join(logDir, `${roleName}.events.jsonl`)
  const stderrFile = path.join(logDir, `${roleName}.stderr.log`)
  const outMsgFile = path.join(logDir, `${roleName}.last.txt`)
  const spawn = buildAgentSpawnSpec(roleSpec, { ...input, studio, outMsgFile })
  fs.rmSync(outMsgFile, { force: true })
  return async () => {
    try {
      const { code } = await runProcess({ ...spawn, cwd, eventsFile, stderrFile, timeoutSec: roleSpec.timeoutSec, signal })
      if (code !== 0) throw new Error(`${roleName} 退出码非零 (${code})，见 ${stderrFile}`)
      const outMsg = fs.readFileSync(outMsgFile, 'utf8')
      const turn=await readCodexTurn(eventsFile, outMsg, roleName)
      if(turn.generation) {
        signal?.throwIfAborted()
        collectGenerations(path.join(process.env.CODEX_HOME || path.join(homedir(), '.codex'),'generated_images'),
          logDir,turn.generation)
      }
      return {response:turn.response}
    } catch (error) {
      fs.appendFileSync(stderrFile, '\n' + String(error) + '\n')
      throw error
    }
  }
}
