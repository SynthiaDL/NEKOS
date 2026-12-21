import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import { readJson, writeJsonAtomic, sameFile } from '../shared/files.ts'
import { promptOf } from '../config.ts'
import { project } from '../image/matte.ts'
import { decodePng } from '../image/png.ts'
import { standardPath, studioCall, submission, brief, type Batch } from '../agent/studio.ts'
import { isPlainObject } from '../contracts/manifest-boundary.ts'
import type { Cell } from '../contracts/spec.ts'

export async function paint(
  ctx: Batch,
  cell: Cell,
  images: string[],
  folder: string,
  feedback: unknown,
  prior?: string,
) {
  if (prior && (!images.length || !sameFile(images[0], prior))) throw new Error('原画返修缺少指定上轮输入')
  const checkNewPainting = (candidate: string) => {
    // Re-offering the actual prior is a valid no-change candidate. It
    // must still pass through selection, which retains that edition.
    if (prior && sameFile(candidate, prior)) return
    if (images.some((i) => sameFile(i, candidate))) throw new Error('未形成新差分 ' + cell.id)
  }
  const { config, signal, runner } = ctx
  const role = 'design_producer'
  const variables = {
    BRIEF: brief(ctx.spec, cell),
    STANDARD: fs.readFileSync(standardPath, 'utf8'),
    INPUTS: JSON.stringify(images.map((_, i) => i + 1)),
    FEEDBACK: JSON.stringify(feedback),
  }
  const prompt = promptOf(config.roles[role], variables)
  const file = path.join(folder, 'source.png'),
    receipt = path.join(folder, 'paint.json')
  fs.mkdirSync(folder, { recursive: true })
  if (fs.existsSync(receipt)) {
    const r = readJson(receipt)
    if (
      !isPlainObject(r) ||
      typeof r.job !== 'string' ||
      !/^job-[a-zA-Z0-9]+$/.test(r.job) ||
      r.prompt !== prompt ||
      !isDeepStrictEqual(r.role, config.roles[role])
    )
      throw new Error('原画计划已变化 ' + cell.id)
    const task = path.join(folder, r.job)
    const saved = submission(task, readJson(path.join(task, 'response.json')), config.outputs[role])
    if (
      !images.every((f, i) => sameFile(f, path.join(task, 'inputs', 'sample-' + (i + 1) + '.png'))) ||
      !sameFile(file, saved.file) ||
      !sameFile(path.join(folder, 'master.xcf'), saved.xcf)
    )
      throw new Error('原画证据已变化 ' + cell.id)
    checkNewPainting(file)
    return
  }
  const task = fs.mkdtempSync(path.join(folder, 'job-'))
  const selected = await studioCall({
    config,
    role,
    signal,
    runner,
    images,
    folder: task,
    variables,
    charge: () => ctx.charge(role, cell.id),
  })
  checkNewPainting(selected.file)
  // Keep a rejected first submission in its job folder, never as the
  // reusable drawing. Revisions pass pixel checks before registration.
  if (!prior) project(ctx.spec, decodePng(fs.readFileSync(selected.file)))
  fs.copyFileSync(selected.file, file)
  fs.copyFileSync(selected.xcf, path.join(folder, 'master.xcf'))
  writeJsonAtomic(receipt, {
    job: path.basename(task),
    prompt,
    role: config.roles[role],
    summary: selected.summary,
  })
  ctx.emit('原画交付 ' + cell.id + ' ' + selected.width + '×' + selected.height)
}
