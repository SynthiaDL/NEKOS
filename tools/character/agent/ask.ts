import { evidenceCopies } from './receipts.ts'
import { requestJson } from './request.ts'
import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import { promptOf, type RoleName } from '../config.ts'
import { readJson, replaceFileAtomic, writeJsonAtomic, sameFile } from '../shared/files.ts'
import { isPlainObject } from '../contracts/manifest-boundary.ts'
import type { AgentContext } from './tasks.ts'

type Reader = Exclude<RoleName, 'design_producer' | 'design_group'>
// Every reader gets only its designated inputs and anonymous image copies.
// The host checks the raw reply before publishing a reusable receipt.
export async function ask<T>(
  ctx: AgentContext,
  role: Reader,
  dir: string,
  vars: Record<string, string>,
  images: string[],
  decode: (reply: Record<string, unknown>) => T,
): Promise<T> {
  const roleSpec = ctx.config.roles[role]
  const prompt = promptOf(roleSpec, vars)
  const output = ctx.config.outputs[role]
  const request = { role, roleSpec, prompt, schema: output.readSchema(), count: images.length }
  const receipt = path.join(dir, 'receipt.json')
  const pending = path.join(dir, 'receipt.pending.json')
  const attempt = () => {
    fs.mkdirSync(dir, { recursive: true })
    const folder = fs.mkdtempSync(path.join(dir, 'attempt-'))
    const proof = evidenceCopies(images, folder)
    proof.prepare()
    return { folder, ...proof }
  }
  const commit = (folder: string, reply: Record<string, unknown>, reusedFrom?: string) => {
    const record = { job: path.basename(folder), request, reply, ...(reusedFrom ? { reusedFrom } : {}) }
    // Keep the old index until both copies of this submission are durable.
    // A failed final rename leaves exactly one named candidate for recovery.
    writeJsonAtomic(pending, record)
    writeJsonAtomic(path.join(folder, 'submitted.json'), record)
    replaceFileAtomic(pending, receipt)
  }
  const candidates = [receipt, pending]
  if (
    ctx.priorReviews &&
    ['macro_read', 'macro_pick', 'micro_game', 'micro_inspect', 'micro_identity', 'micro_cross'].includes(role)
  ) {
    const relative = path.relative(ctx.priorReviews.work, dir)
    if (path.isAbsolute(relative) || relative.startsWith('..')) throw new Error('审校缓存超出当前阶段')
    candidates.push(...ctx.priorReviews.sealed.map((old) => path.join(old, relative, 'receipt.json')))
  }
  for (const file of candidates) {
    if (!fs.existsSync(file)) continue
    const prior = readJson(file)
    if (!isPlainObject(prior) || typeof prior.job !== 'string' || !/^attempt-[a-zA-Z0-9]+$/.test(prior.job))
      throw new Error('审校回执来源无效')
    const old = path.join(path.dirname(file), prior.job)
    const submitted = path.join(old, 'submitted.json')
    if (file === pending && !fs.existsSync(submitted)) continue
    if (!fs.lstatSync(old).isDirectory() || !sameFile(file, submitted)) throw new Error('审校回执已变化')
    if (!equal(prior.request, request) || !evidenceCopies(images, old).matches()) continue
    const reply = output.decode(prior.reply)
    const decoded = decode(reply)
    if (file === pending) replaceFileAtomic(pending, receipt)
    else if (file !== receipt) commit(attempt().folder, reply, file)
    ctx.emit('复用 ' + role)
    return decoded
  }
  ctx.signal?.throwIfAborted()
  const job = attempt()
  const raw = await requestJson(ctx, role, job.folder, prompt, job.copies)
  if (!job.matches()) throw new Error('审校图像被改动')
  const reply = output.decode(raw)
  const decoded = decode(reply)
  commit(job.folder, reply)
  return decoded
}

/** One attachment per distinct original, with a one-based index per version. */
export function indexOriginals(files: string[]) {
  const images: string[] = []
  const slots = files.map((file) => {
    const found = images.findIndex((old) => sameFile(old, file))
    return found < 0 ? images.push(file) : found + 1
  })
  return {
    images,
    slots,
    verify() {
      if (files.some((f, i) => !sameFile(f, images[slots[i] - 1]))) throw new Error('复用的返修图像发生变化')
    },
  }
}
