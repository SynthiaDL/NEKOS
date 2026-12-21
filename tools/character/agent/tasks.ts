import type { PipelineConfig } from '../config.ts'
import type { RoleRunner } from './runner.ts'

// Reserve a call immediately before dispatch. A failed save has no external effect.
interface Budget {
  budget: { totalModelCalls: number; maxCalls: number }
  signal?: AbortSignal
  save: () => void
}
export class BudgetExhaustedError extends Error {}
export function charge(ctx: Budget) {
  ctx.signal?.throwIfAborted()
  if (ctx.budget.totalModelCalls >= ctx.budget.maxCalls) {
    throw new BudgetExhaustedError(
      `模型调用预算上限 ${ctx.budget.maxCalls}，已消耗 ${ctx.budget.totalModelCalls}`,
    )
  }
  ctx.budget.totalModelCalls++
  try {
    ctx.save()
  } catch (error) {
    // No role was dispatched if the reservation never reached disk.
    ctx.budget.totalModelCalls--
    throw error
  }
}

export interface AgentContext extends Budget {
  config: PipelineConfig
  emit: (message: string) => void
  roleRunner: 'codex' | RoleRunner
  priorReviews?: { work: string; sealed: string[] }
}
