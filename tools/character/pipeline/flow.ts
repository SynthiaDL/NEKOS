import fs from 'node:fs'
import path from 'node:path'
import { limits, type Limits } from '../design/brief.ts'
import type { Review } from './signoff.ts'
import { portfolio, type BatchRecord, type Portfolio } from './batches.ts'
import { readJson } from '../shared/files.ts'
import {
  isPlainObject,
  requirePositiveInt as positive,
  requireNonNegInt as uint,
  requireNonEmptyString as text,
} from '../contracts/manifest-boundary.ts'

const statuses = ['awaiting_review', 'running', 'ready', 'escalated', 'budget', 'cancelled', 'error'] as const
export type Flow = {
  kind: 'art-design'
  root: string
  design: string
  config: string
  status: (typeof statuses)[number]
  totalModelCalls: number
  maxCalls: number
  limits: Limits
  batches: BatchRecord[]
  review?: Review
  designPath?: string
  deliveryPath?: string
  explorationStop?: string
  lastError?: string
}
export const fileAt = (root: string) => path.join(root, 'art-state.json')
const fields: (keyof Flow)[] = [
  'kind', 'root', 'design', 'config', 'status', 'totalModelCalls', 'maxCalls', 'limits',
  'batches', 'review', 'designPath', 'deliveryPath', 'explorationStop', 'lastError',
]

export function readState(root: string) {
  const file = fileAt(root)
  if (!fs.existsSync(file)) throw new Error('缺少设计断点')
  const raw = readJson(file)
  if (
    !isPlainObject(raw) ||
    raw.kind !== 'art-design' ||
    raw.root !== root ||
    !Array.isArray(raw.batches) ||
    !statuses.some((status) => status === raw.status) ||
    Object.keys(raw).some((key) => !fields.some((name) => name === key))
  )
    throw new Error('设计断点无效，请在新目录重新提交原画候选')
  text(raw.design, '设计委托')
  text(raw.config, '岗位配置')
  const caps = limits(raw.limits)
  const used = portfolio(root, raw.batches)
  if (
    uint(raw.totalModelCalls, '已用调用') > positive(raw.maxCalls, '调用上限') ||
    used.repairs > caps.design ||
    used.explored > caps.exploration
  )
    throw new Error('断点预算不符')
  if (raw.review !== undefined && !isPlainObject(raw.review)) throw new Error('无效的人工定稿记录')
  if (raw.status === 'awaiting_review' && (!raw.review || raw.review.decision !== undefined))
    throw new Error('人工定稿断点无效')
  if (raw.status === 'ready') {
    if (!isPlainObject(raw.review?.decision) || raw.review.decision.action !== 'approve' ||
        typeof raw.designPath !== 'string' || typeof raw.deliveryPath !== 'string')
      throw new Error('缺少人工定稿凭据或交付目录')
  } else if (raw.designPath !== undefined || raw.deliveryPath !== undefined) {
    throw new Error('未定稿的任务不能有交付记录')
  }
  return { flow: raw as Flow, evidence: used }
}

// A pending human edit takes priority over automated repair and exploration.
export function nextDesign(flow: Flow, evidence: Portfolio) {
  const { winner, pending, repairs, explored } = evidence
  const { review, batches, limits } = flow
  if (review && !review.decision) {
    return winner ? { kind: 'signoff' } as const : { kind: 'escalated' } as const
  }
  if (review?.decision?.action === 'repair') {
    if (repairs >= limits.design) return { kind: 'budget' } as const
    return { kind: 'repair', feedback: review.decision } as const
  }
  if (!batches.length) return { kind: 'initial' } as const
  if (pending.length && repairs < limits.design) return { kind: 'repair' } as const
  if (!winner) return { kind: 'escalated' } as const
  const last = batches.at(-1)!
  const noGain = last.mode === 'explore' && winner === last.versions[0].parent
  if (explored < limits.exploration && !noGain) return { kind: 'explore' } as const
  return { kind: 'signoff' } as const
}
