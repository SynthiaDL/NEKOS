import type { RoleRunner } from './runner.ts'
import { runIsolated } from './request.ts'
import { evidenceCopies } from './receipts.ts'
import fs from 'node:fs'
import path from 'node:path'
import { decodePng } from '../image/png.ts'
import { checkXcfHeader } from '../image/xcf.ts'
import { requireNonEmptyString } from '../contracts/manifest-boundary.ts'
import type { RoleOutput } from '../contracts/output.ts'
import { promptOf, type AgentSpec, type ArtRole } from '../config.ts'
import { writeJsonAtomic } from '../shared/files.ts'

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
  role: ArtRole
  spec: AgentSpec
  output: RoleOutput
  startup: number
  folder: string
  images: string[]
  variables: Record<string, string>
  expectedPrompt?: string
  charge: () => void
  runner: 'codex' | RoleRunner
  signal?: AbortSignal
}

export async function paintInStudio(job: Workshop) {
  const { spec, output, role, folder, images, variables, signal, runner } = job
  output.readSchema()
  const prompt = promptOf(spec, variables)
  if(job.expectedPrompt!==undefined&&prompt!==job.expectedPrompt)throw Error('委托内容已变化，请重新确认')
  fs.mkdirSync(folder,{recursive:true})
  fs.writeFileSync(path.join(folder,'commission.txt'),prompt,{flag:'wx'})
  const inputs = path.join(folder, 'inputs')
  fs.mkdirSync(inputs, { recursive: true })
  const proof = evidenceCopies(images, inputs)
  proof.prepare()
  const response = await runIsolated(runner, {
    roleName: role,
    roleSpec: spec,
    logDir: folder,
    studioTimeoutSec: job.startup,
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
