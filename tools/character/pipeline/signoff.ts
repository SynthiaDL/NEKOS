import { renderReview } from '../human/render.ts'
import { randomUUID } from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import { createJsonOnce, readJson, writeJsonAtomic, sameFile } from '../shared/files.ts'
import { isPlainObject, requireNonEmptyString as text, validateRect } from '../contracts/manifest-boundary.ts'
import { decodePng } from '../image/png.ts'
import type { BatchRecord, Portfolio } from './batches.ts'
import type { Plan } from '../design/revision.ts'
import type { EditRegion } from '../design/jobs.ts'

export type Feedback = { cell: string; goal: string; allowed: EditRegion[] }
export type Decision = { ticket: string; candidate: string; action: 'approve' | 'repair'; edits: Feedback[] }
export type Review = {
  ticket: string
  page: string
  candidates: string[]
  recommended: string
  decision?: Decision
}

// A newly established omission invalidates the old shortlist.
function shortlist(batches: BatchRecord[]) {
  const ids: string[] = []
  for (const b of batches) {
    if (!b.winner) ids.length = 0
    if (b.winner) for (const v of b.versions) if (v.accepted && v.passed) ids.push(v.id)
  }
  return ids
}
function ticketData(root: string, batches: BatchRecord[], ticket: string) {
  const candidates = shortlist(batches),
    recommended = batches.at(-1)?.winner
  if (!recommended || !candidates.includes(recommended)) throw Error('没有合格的整套原画')
  const page = path.join(root, 'human', ticket, 'index.html')
  return { ticket, page, candidates, recommended }
}
function binding(root: string, batches: BatchRecord[], review: Review) {
  const { decision, ...info } = review
  if (
    typeof info.ticket !== 'string' ||
    !/^[a-f0-9-]{36}$/.test(info.ticket) ||
    !equal(ticketData(root, batches, info.ticket), info)
  )
    throw Error('人工定稿批次或候选不匹配')
  return { ...info, root, attempts: batches.map((b) => b.folder) }
}
export function issueReview(root: string, batches: BatchRecord[], prior: Portfolio, plan: Plan): Review {
  const review = ticketData(root, batches, randomUUID())
  const dir = path.dirname(review.page)
  const sets = review.candidates.map((id) => {
    const out = prior.versions.get(id)!.at(-1)!.out
    const base = path.relative(dir, out).split(path.sep).join('/')
    return { id, base }
  })
  const { spec } = plan.brief
  const cells = spec.cells.map((c) => ({ id: c.id, label: c.pose.label + ' · ' + c.outfit.label }))
  const last = batches.at(-1)!
  const outcome = last.feedback
    ? {
        from: last.feedback.candidate,
        edits: last.feedback.edits,
        results: last.versions.map((v) => ({
          id: v.id,
          eligible: v.passed && v.accepted,
          reason: v.reason,
        })),
      }
    : null
  const data = {
    name: spec.name,
    cells,
    sets,
    ticket: review.ticket,
    recommended: review.recommended,
    outcome,
    maxJobs: plan.maxJobs,
  }
  const page = renderReview(data)
  fs.mkdirSync(dir, { recursive: true })
  writeJsonAtomic(path.join(dir, 'issued.json'), binding(root, batches, review))
  fs.writeFileSync(review.page, page, { flag: 'wx' })
  fs.copyFileSync(review.page, path.join(dir, 'issued.html'), fs.constants.COPYFILE_EXCL)
  return review
}
function decode(raw: unknown, review: Review, prior: Portfolio, plan: Plan): Decision {
  if (
    !isPlainObject(raw) ||
    raw.ticket !== review.ticket ||
    typeof raw.candidate !== 'string' ||
    !review.candidates.includes(raw.candidate) ||
    !Array.isArray(raw.edits) ||
    (raw.action !== 'approve' && raw.action !== 'repair')
  )
    throw Error('人工回执过期、跨任务或候选不合格')
  const { candidate, action, edits } = raw
  if ((action === 'approve') !== (edits.length === 0) || edits.length > plan.maxJobs)
    throw Error('批准不得夹带返修，返修需要有效目标且不能超过派工上限')
  const seen = new Set<string>()
  const out = prior.versions.get(candidate)!.at(-1)!.out
  const targets = edits.map((e) => {
    if (
      !isPlainObject(e) ||
      typeof e.cell !== 'string' ||
      !plan.brief.spec.cells.some((c) => c.id === e.cell) ||
      seen.has(e.cell) ||
      !Array.isArray(e.allowed)
    )
      throw Error('反馈格无效、重复或授权区域缺失')
    seen.add(e.cell)
    const goal = text(e.goal, '人工修改要求')
    const image = decodePng(fs.readFileSync(path.join(out, 'originals', e.cell + '.png')))
    const allowed = e.allowed.map((r) => validateRect(r, image, '人工返修区域'))
    return { cell: e.cell, goal, allowed }
  })
  const decision: Decision = { ticket: review.ticket, candidate, action, edits: targets }
  if (!equal(decision, raw)) throw Error('人工反馈有未知字段或不规范内容')
  return decision
}
export function verifyReview(
  root: string,
  batches: BatchRecord[],
  review: Review,
  prior: Portfolio,
  plan: Plan,
): Portfolio {
  const expected = binding(root, batches, review)
  const dir = path.dirname(review.page)
  if (
    !equal(readJson(path.join(dir, 'issued.json')), expected) ||
    !sameFile(review.page, path.join(dir, 'issued.html'))
  )
    throw Error('人工选稿页面或版本凭据已变化')
  let approved: string | undefined
  if (review.decision) {
    const decision = decode(readJson(path.join(dir, 'decision.json')), review, prior, plan)
    if (!equal(decision, review.decision)) throw Error('人工定稿记录已变化')
    if (decision.action === 'approve') approved = decision.candidate
  }
  return { ...prior, approved }
}
export function importReview(file: string, review: Review, prior: Portfolio, plan: Plan) {
  const decision = decode(readJson(path.resolve(file)), review, prior, plan)
  const dest = path.join(path.dirname(review.page), 'decision.json')
  // An interrupted import can leave its exclusive receipt just before the
  // checkpoint commit. Only the same decision can complete that transaction.
  if (fs.existsSync(dest)) {
    if (!equal(readJson(dest), decision)) throw Error('已登记的人工回执不同，请用原回执恢复')
  } else {
    createJsonOnce(dest, decision)
  }
  review.decision = decision
}
