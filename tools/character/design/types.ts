import type { Feedback } from '../pipeline/signoff.ts'
import type { requirementProjection } from '../review/requirements.ts'
import type { ActorSpec } from '../contracts/spec.ts'
import type { AgentContext } from '../agent/tasks.ts'
import type { Defect, Preference } from '../contracts/manifest.ts'
import type { renderViews } from './adv.ts'
export type Camera = 'full' | 'thigh' | 'waist'
export interface Behavior {
  id: string
  intent: string
  usage: 'state' | 'event' | 'transition'
  cells: string[]
  cameras: Camera[]
  candidates: { png: string; camera: Camera }[]
}
export interface DesignBrief {
  spec: ActorSpec
  reference: string
  background: string
  lines: [string, string]
  behaviors: Behavior[]
  candidateCount: number
}
export interface DesignRound {
  ctx: AgentContext
  brief: DesignBrief
  round: number
  dir: string
  out: string
  previous?: string
  source: string
  requirements: ReturnType<typeof requirementProjection>['requirements'] & {
    feedback?: Feedback[]
  }
  views: typeof renderViews
}
export interface DesignResult {
  defects: Defect[]
  preferences: Preference[]
  summary: string
}
export interface DesignChoice {
  cell: string
  camera: Camera
  preserve: string[]
}
