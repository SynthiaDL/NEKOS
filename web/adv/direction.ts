import {readStaging} from './staging.ts'
import { portraits } from './portraits.ts'
import { reactionText, type Line } from './line.ts'

type Cast = readonly { id: string, x: number, focus: boolean, expression: ReturnType<typeof readExpression> }[]

function requireFrame(condition: unknown): asserts condition {
  if (!condition) throw new TypeError('立绘分镜不合法')
}

function expressionId(id: unknown) {
  requireFrame(typeof id === 'string' && Object.hasOwn(portraits.expressions.labels, id))
  return id
}

function eyeId(actorId: string, id: unknown) {
  if (id === null) return null
  requireFrame(typeof id === 'string' && portraits.actorHasEye(actorId, id))
  return id
}

export function readExpression(value: unknown, line: Line, actorId: string) {
  if (value === null) return null
  requireFrame(value && typeof value === 'object' && 'initial' in value && 'initial_eye' in value && 'after' in value &&
    Object.keys(value).length === 3)
  const initial = expressionId(value.initial)
  const initial_eye = eyeId(actorId, value.initial_eye)
  requireFrame(Array.isArray(value.after) && value.after.length <= 2)
  const after: { phrase: string, target: string, eye: string | null }[] = []
  if (!value.after.length) return { initial, initial_eye, after }
  const text = reactionText(line)
  let end = 0
  for (const item of value.after as unknown[]) {
    requireFrame(item && typeof item === 'object' && 'phrase' in item && 'target' in item && 'eye' in item &&
      Object.keys(item).length === 3)
    const { phrase } = item
    const target = expressionId(item.target)
    const eye = eyeId(actorId, item.eye)
    const previous = after.at(-1)
    const prevTarget = previous ? previous.target : initial
    const prevEye = previous ? previous.eye : initial_eye
    requireFrame(target !== prevTarget || eye !== prevEye)
    requireFrame(typeof phrase === 'string' && phrase && phrase.trim() === phrase && !/\p{Cs}/u.test(phrase))
    // Count overlapping occurrences too. Different phrases may overlap if their ends advance.
    const at = text.indexOf(phrase)
    requireFrame(at >= 0 && at === text.lastIndexOf(phrase) && at + phrase.length > end)
    end = at + phrase.length
    after.push({ phrase, target, eye })
  }
  return { initial, initial_eye, after }
}

export function framing(camera: unknown, cue: unknown, action: unknown, cast: Cast, plan?: unknown, page?:number) {
  const n = cast.length
  requireFrame((camera === 'empty' && !n) || (camera === 'near' && n === 1) ||
    (camera === 'normal' && (n === 1 || n === 2)) || (camera === 'group' && n >= 3 && n <= portraits.capacity))
  requireFrame(cue === 'hold' || cue === 'cut' || cue === 'enter' || cue === 'exit' || cue === 'exchange')
  requireFrame(action === null || action === 'look' || action === 'lift')
  let targets = 0
  const seen = new Set<string>()
  cast.forEach(({ id, x, focus }, i) => {
    requireFrame(portraits.actors.has(id) && !seen.has(id) && Number.isInteger(x) && x >= 0 && x <= 100 && (!i || cast[i-1].x < x))
    seen.add(id)
    if (focus) targets++
  })
  requireFrame(targets === 1 || (targets === n && action === null))
  // Existing saves retain the original action for inspection. A retired
  // reaction contributes neither movement nor a delay to the page.
  const staging=readStaging(plan,cast,cue,page)
  return {camera, cue, ...(staging ? {staging}:{}), action: action === 'look' ? null : action} as const
}

export type Framing = ReturnType<typeof framing>
export type Direction = Framing & {actors: Cast}

export const portraitUrl = (id: string) => '/api/adv/actors/v1/' + id + '.png'

export function stageFor(frame: Direction | undefined) {
  if (!frame) return { actors: [], motion: 'cut' as const }
  const {camera, cue, action} = frame
  const actors = frame.actors.map(a => ({...a, src: portraitUrl(a.id)}))
  const motion = !frame.staging?.moves.length && action === null && (cue === 'hold' || cue === 'cut') ? 'cut' : 'step'
  return {actors, motion, camera, cue, action,...(frame.staging?{staging:frame.staging}:{})} as const
}
