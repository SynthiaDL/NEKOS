import type { ActorSpec, Cell } from '../contracts/spec.ts'
import { type AgentContext, charge } from './tasks.ts'
import { runIsolated } from './request.ts'
import { evidenceCopies } from './receipts.ts'
import fs from 'node:fs'
import path from 'node:path'
import { decodePng } from '../image/png.ts'
import { checkXcfHeader } from '../image/xcf.ts'
import { requireNonEmptyString } from '../contracts/manifest-boundary.ts'
import type { RoleOutput } from '../contracts/output.ts'
import { promptOf, renderPromptTemplate, type PipelineConfig } from '../config.ts'
import { writeJsonAtomic } from '../shared/files.ts'

export const standardPath = path.join(import.meta.dirname, '../design/standard.md')

export function submission(folder: string, raw: unknown, output: RoleOutput) {
  const reply = output.decode(raw)
  const summary = requireNonEmptyString(reply.summary, 'summary')
  if (typeof reply.submission !== 'string' || !/^[0-9a-f]{32}$/.test(reply.submission))
    throw new Error('工作室未交付 ' + summary)
  const dir = path.join(folder, reply.submission)
  if (!fs.lstatSync(dir).isDirectory()) throw new Error('候选目录无效')
  const file = path.join(dir, 'candidate.png'),
    xcf = path.join(dir, 'master.xcf')
  for (const output of [file, xcf]) if (!fs.lstatSync(output).isFile()) throw new Error('工作室交付文件无效')
  checkXcfHeader(xcf, '候选母版')
  const { width, height } = decodePng(fs.readFileSync(file))
  return { summary, file, xcf, width, height }
}
interface Workshop {
  config: PipelineConfig
  role: 'design_producer'
  folder: string
  images: string[]
  variables: Record<string, string>
  charge: () => void
  runner: AgentContext['roleRunner']
  signal?: AbortSignal
}
export async function studioCall(job: Workshop) {
  const { config, role, folder, images, variables, signal, runner } = job
  const spec = config.roles[role]
  const output = config.outputs[role]
  output.readSchema()
  const prompt = promptOf(spec, variables)
  const inputs = path.join(folder, 'inputs')
  fs.mkdirSync(inputs, { recursive: true })
  const proof = evidenceCopies(images, inputs)
  proof.prepare()
  const response = await runIsolated(runner, {
    roleName: role,
    roleSpec: spec,
    logDir: folder,
    studioTimeoutSec: config.studio.timeoutSec,
    prompt,
    attachImages: proof.copies,
    signal,
  }, job.charge)
  if (!proof.matches()) throw new Error('工作室输入改变')
  const reply: unknown = JSON.parse(response)
  const selected = submission(folder, reply, output)
  writeJsonAtomic(path.join(folder, 'response.json'), reply)
  return selected
}

export function makeBatch(ctx: AgentContext, spec: ActorSpec, label = '') {
  return {
    spec,
    config: ctx.config,
    signal: ctx.signal,
    runner: ctx.roleRunner,
    emit: ctx.emit,
    charge(role: string, id: string) {
      ctx.emit(role + ' · ' + label + id + ' · ' + (ctx.budget.totalModelCalls + 1) + '/' + ctx.budget.maxCalls)
      charge(ctx)
    },
  }
}
export type Batch = ReturnType<typeof makeBatch>

export function brief(spec: ActorSpec, cell: Cell) {
  const file = path.resolve(import.meta.dirname, '../prompts/design-brief.txt')
  return renderPromptTemplate(fs.readFileSync(file, 'utf8'), {
    NAME: spec.name,
    IDENTITY: spec.identity,
    POSE: cell.pose.label,
    ACTION: cell.pose.brief,
    OUTFIT: cell.outfit.label,
    COSTUME: cell.outfit.brief,
    DESIGN: spec.accessories.join('、'),
    CANVAS: JSON.stringify(spec.canvas),
    BACKGROUND: JSON.stringify(spec.background),
  })
}
