import fs from 'node:fs'
import path from 'node:path'
import { importReview, issueReview, verifyReview } from './signoff.ts'
import { deliverDesign } from './delivery.ts'
import { nextExecution, startExecution } from './execution.ts'
import { workMedia } from './work-media.ts'
import { fileAt, nextDesign, readState, type Flow } from './flow.ts'
import { loadDesign, designInputs, limits, type Limits } from '../design/brief.ts'
import type { DesignRound } from '../design/types.ts'
import { portfolio, runBatch, batchName, explorationReserve, alternativeRepairReserve, type Portfolio } from './batches.ts'
import { renderViews } from '../design/adv.ts'
import { readJson, writeJsonAtomic } from '../shared/files.ts'
import { requirePositiveInt as positive, requireNonEmptyString as text } from '../contracts/manifest-boundary.ts'
import { DEFAULT_CONFIG_PATH, validatePipelineConfig } from '../config.ts'
import { BudgetExhaustedError, type AgentContext } from '../agent/tasks.ts'
import type { RoleRunner } from '../agent/runner.ts'

export interface ArtOptions {
  actorDir: string
  designSpecPath?: string
  feedbackPath?: string
  configPath?: string
  repairs?: Partial<Limits>
  resume?: boolean
  dryRun?: boolean
  maxCalls?: number
  concurrency?: number
  quiet?: boolean
  onProgress?: (msg: string) => void
  signal?: AbortSignal
  deps?: {
    roleRunner?: RoleRunner
    views?: DesignRound['views']
  }
}

export async function runArtPipeline(opts: ArtOptions) {
  const root = path.resolve(opts.actorDir)
  if (opts.resume && !fs.existsSync(fileAt(root))) throw new Error('缺少设计断点')
  const sequence = opts.resume && !opts.dryRun ? nextExecution(root) : 1
  const prepared = prepare(root, opts)
  const finish = opts.dryRun || prepared.flow.status === 'ready' ? undefined : startExecution(root, sequence)
  try {
    return await execute(opts, prepared)
  } finally {
    finish?.()
  }
}

function prepare(root: string, opts: ArtOptions) {
  const restored = opts.resume ? readState(root) : undefined
  const prior = restored?.flow
  // Once approval is recorded, a retry can only finish or verify its delivery.
  if (
    prior?.review?.decision?.action === 'approve' &&
    (opts.feedbackPath !== undefined ||
      (opts.maxCalls ?? prior.maxCalls) !== prior.maxCalls ||
      (opts.repairs?.design ?? prior.limits.design) !== prior.limits.design ||
      (opts.repairs?.exploration ?? prior.limits.exploration) !== prior.limits.exploration)
  )
    throw new Error('原画已定稿，如需修改请在新目录新建任务')
  if (opts.feedbackPath !== undefined && (opts.dryRun || prior?.status !== 'awaiting_review'))
    throw new Error('人工回执只可在待定稿时通过 --resume 导入一次')
  if (!prior && fs.existsSync(fileAt(root))) throw new Error('已有设计记录，请续跑')
  if (!prior && fs.existsSync(root) && (!fs.lstatSync(root).isDirectory() || fs.readdirSync(root).length))
    throw new Error('新设计任务需要空目录，请保留旧任务并在新目录重新提交原画候选')
  const design = path.resolve(text(opts.designSpecPath ?? prior?.design, '设计委托'))
  const configPath = path.resolve(opts.configPath ?? prior?.config ?? DEFAULT_CONFIG_PATH)
  if (prior && (prior.design !== design || prior.config !== configPath))
    throw new Error('不能切换设计输入或岗位配置，请在新目录新建任务')
  const plan = loadDesign(design)
  const config = validatePipelineConfig(readJson(configPath), path.dirname(configPath))
  const caps = limits({ ...(prior?.limits ?? plan.repairs), ...opts.repairs })
  if (caps.exploration && !plan.explorations.length) throw new Error('探索额度缺少明确目标')
  if (caps.exploration && plan.explorations.length > plan.maxJobs)
    throw new Error('探索目标格数超过派工上限')
  const maxCalls = positive(opts.maxCalls ?? prior?.maxCalls ?? config.budget.maxTotalModelCalls, '岗位总预算')
  if (opts.concurrency !== undefined) config.budget.concurrency = positive(opts.concurrency, '并发')
  if (config.budget.concurrency > 8) throw new Error('并发范围为 1–8')
  config.budget.maxTotalModelCalls = maxCalls
  const flow: Flow = prior ?? {
    kind: 'art-design',
    root,
    design,
    config: configPath,
    status: 'running',
    totalModelCalls: 0,
    maxCalls,
    limits: caps,
    batches: [],
  }
  if (
    flow.totalModelCalls > maxCalls ||
    (prior && (Object.keys(caps) as (keyof Limits)[]).some((k) => caps[k] < prior.limits[k]))
  )
    throw new Error('不能缩减已承诺的设计预算或低于已用岗位数')
  return { flow, plan, config, restored, caps, maxCalls }
}

async function execute(opts: ArtOptions, { flow, plan, config, restored, caps, maxCalls }: ReturnType<typeof prepare>) {
  const { root, design } = flow
  const checkInput = (create = false) => designInputs(root, design, flow.config, plan, config, create)
  const brief = restored ? checkInput() : opts.dryRun ? plan.brief : checkInput(true)
  const activePlan = { ...plan, brief }
  const checkDesign = (validated?: Portfolio) => {
    if (!validated) checkInput()
    const evidence = validated ?? portfolio(root, flow.batches)
    return flow.review ? verifyReview(root, flow.batches, flow.review, evidence, activePlan) : evidence
  }
  const checked = checkDesign(restored?.evidence ?? portfolio(root, flow.batches))
  if (flow.status === 'ready') {
    deliverDesign(flow, checked, activePlan)
    if (!opts.dryRun) return flow
  }
  if (opts.dryRun)
    return {
      dryRun: true,
      limits: caps,
      maxCalls,
      used: flow.totalModelCalls,
      actor: plan.brief.spec.actorId,
      cells: plan.brief.spec.cells.map((c) => c.id),
      candidates: plan.brief.candidateCount,
      maxJobs: plan.maxJobs,
      reclaimableMedia: workMedia(flow, checked, 'preview'),
      explorationReserve: caps.exploration ? explorationReserve(plan) : 0,
    }
  const emit = (v: string) => {
    opts.onProgress?.(v)
    if (!opts.quiet) console.error(v)
  }
  const persist = () => writeJsonAtomic(fileAt(root), flow)
  function reclaim(evidence: Portfolio, mode: 'resume' | 'commit') {
    if (opts.signal?.aborted) return
    const { paths, bytes, retained } = workMedia(flow, evidence, mode)
    if (paths.length) emit(`已回收工作副本 ${paths.length} 份 · ${bytes} 字节`)
    if (retained.length) emit('工作副本无法安全回收，已保留 ' + retained.join('、'))
  }
  if (restored) reclaim(checked, 'resume')
  function canStart(mode: 'initial' | 'repair' | 'explore', evidence: Portfolio, feedback: boolean) {
    const reserve =
      mode === 'explore'
        ? explorationReserve(activePlan)
        : mode === 'repair' && evidence.winner && !feedback
          ? alternativeRepairReserve(activePlan, evidence)
          : 0
    const work = path.join(root, 'design', batchName(mode, evidence), 'work')
    if (flow.totalModelCalls + reserve <= maxCalls || fs.existsSync(work)) return true
    flow.explorationStop = '剩余额度无法保障备选稿完成制作与独立验收，保留已有通过稿'
    emit(flow.explorationStop)
    return false
  }
  const extend =
    caps.exploration > flow.limits.exploration ||
    (caps.design > flow.limits.design && flow.batches.at(-1)?.pending.length) ||
    (flow.explorationStop && maxCalls > flow.maxCalls)
  flow.limits = caps
  flow.maxCalls = maxCalls
  if (opts.feedbackPath !== undefined) {
    importReview(opts.feedbackPath, flow.review!, checked, activePlan)
    flow.status = 'running'
    delete flow.lastError
    persist()
  } else if (extend && !flow.review?.decision) {
    delete flow.review
    delete flow.explorationStop
  } else if (flow.status === 'awaiting_review') {
    emit('待人工定稿 · ' + flow.review!.page)
    persist()
    return flow
  }

  // Import and publication have separate durable checkpoints. Resume can
  // finish a previously approved export without consuming a second receipt.
  if (flow.review?.decision?.action === 'approve') {
    const handoff = deliverDesign(flow, checkDesign(), activePlan)
    const ready: Flow = { ...flow, ...handoff, status: 'ready' }
    writeJsonAtomic(fileAt(root), ready)
    emit('人工定稿 · ' + flow.review.decision.candidate + ' · ' + ready.deliveryPath)
    return ready
  }

  const workers: AgentContext = {
    config, emit, signal: opts.signal, budget: flow, save: persist,
    roleRunner: opts.deps?.roleRunner ?? 'codex',
  }
  flow.status = 'running'
  delete flow.lastError
  persist()
  function pause(status: 'budget' | 'escalated', message: string) {
    flow.status = status
    flow.lastError = message
    persist()
    return flow
  }

  function signoff(evidence: Portfolio) {
    if (!evidence.winner)
      throw new Error('缺少可供定稿的完整方案')
    if (!flow.review || flow.review.decision)
      flow.review = issueReview(root, flow.batches, evidence, activePlan)
    flow.status = 'awaiting_review'
    emit('待人工定稿 · ' + flow.review.page)
    persist()
    return flow
  }

  async function designStep(evidence: Portfolio) {
    const next = nextDesign(flow, evidence)
    if (next.kind === 'budget') return pause('budget', '已记录人工反馈，请增加设计返修额度后直接续跑')
    if (next.kind === 'escalated') return pause('escalated', '设计返修预算耗尽，无可交付的合格稿')
    if (next.kind === 'signoff') return signoff(evidence)
    const mode = next.kind
    const feedback = next.kind === 'repair' ? next.feedback : undefined
    const { repairs, explored } = evidence
    if (!canStart(mode, evidence, !!feedback)) return signoff(evidence)
    emit(`Art Design ${mode} · 返修 ${repairs}/${caps.design} · 探索 ${explored}/${caps.exploration}`)
    const result = await runBatch({
      root,
      ctx: workers,
      plan: activePlan,
      prior: evidence,
      mode,
      feedback,
      limits: caps,
      views: opts.deps?.views ?? renderViews,
    })
    checkDesign()
    delete flow.review
    flow.batches.push(result)
    if (feedback && !result.winner)
      return pause('escalated', '历史复核确认原稿也有缺陷，已撤销该轮定稿，续跑后按剩余预算修复')
    if (feedback) flow.review = issueReview(root, flow.batches, portfolio(root, flow.batches), activePlan)
    persist()
  }

  try {
    let evidence = checked
    for (;;) {
      opts.signal?.throwIfAborted()
      const previousCount = flow.batches.length
      const stopped = await designStep(evidence)
      if (flow.batches.length !== previousCount) {
        evidence = checkDesign()
        reclaim(evidence, 'commit')
      }
      if (stopped) return stopped
    }
  } catch (err) {
    flow.status = opts.signal?.aborted ? 'cancelled' : err instanceof BudgetExhaustedError ? 'budget' : 'error'
    flow.lastError = String(err)
    persist()
    if (flow.status === 'error') throw err
    return flow
  }
}
