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

export function readExpression(value: unknown, line: Line) {
  if (value === null) return null
  requireFrame(value && typeof value === 'object' && 'initial' in value && 'after' in value &&
    Object.keys(value).length === 2)
  const initial = expressionId(value.initial)
  const { after } = value
  if (after === null) return { initial, after }
  requireFrame(after && typeof after === 'object' && 'phrase' in after && 'target' in after &&
    Object.keys(after).length === 2)
  const { phrase } = after
  const text = reactionText(line)
  requireFrame(typeof phrase === 'string' && phrase && phrase.trim() === phrase && after.target !== initial)
  const at = text.indexOf(phrase)
  requireFrame(at >= 0 && at === text.lastIndexOf(phrase))
  return { initial, after: { phrase, target: expressionId(after.target) } }
}

export function framing(camera: unknown, cue: unknown, cast: Cast) {
  const n = cast.length
  requireFrame((camera === 'empty' && !n) || (camera === 'near' && n === 1) ||
    (camera === 'normal' && (n === 1 || n === 2)) || (camera === 'group' && n >= 3 && n <= portraits.capacity))
  requireFrame(cue === 'hold' || cue === 'cut' || cue === 'enter' || cue === 'exit' || cue === 'look' || cue === 'lift')
  let targets = 0
  const seen = new Set<string>()
  cast.forEach(({ id, x, focus }, i) => {
    requireFrame(portraits.actors.has(id) && !seen.has(id) && Number.isInteger(x) && x >= 0 && x <= 100 && (!i || cast[i-1].x < x))
    seen.add(id)
    if (focus) targets++
  })
  requireFrame(targets === 1 || (targets === n && cue !== 'look' && cue !== 'lift'))
  return {camera, cue} as const
}

export type Framing = ReturnType<typeof framing>
export type Direction = Framing & {actors: Cast}

export const portraitUrl = (id: string) => '/api/adv/actors/v1/' + id + '.png'

export function stageFor(frame: Direction | undefined) {
  if (!frame) return { actors: [], motion: 'cut' as const }
  const {camera, cue} = frame
  const actors = frame.actors.map(a => ({...a, src: portraitUrl(a.id)}))
  const motion = cue === 'hold' || cue === 'cut' ? 'cut' : 'step'
  return {actors, motion, camera, cue} as const
}
