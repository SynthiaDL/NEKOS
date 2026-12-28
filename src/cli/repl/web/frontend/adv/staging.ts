import { portraits } from './portraits.ts'

const operations = [
  'enter',
  'enter_toward',
  'exit',
  'turn',
  'turn_back',
  'toward',
  'back',
  'swap',
  'join',
  'join_before',
  'lean',
  'lean_hold',
  'straighten',
  'bow'
] as const
const sides = ['auto', 'left', 'right', 'top', 'bottom'] as const
const travelOps = new Set<(typeof operations)[number]>([
  'enter',
  'enter_toward',
  'exit',
  'join',
  'join_before',
  'toward',
  'back',
  'swap'
])
const postureOps = new Set<(typeof operations)[number]>(['lean', 'lean_hold', 'bow', 'straighten'])
export type Move = {
  p: number
  op: (typeof operations)[number]
  who: string
  to: string | null
  side: (typeof sides)[number]
  evidence: string
}
export type Lean = {
  id: string
  dir: -1 | 1
}
export type PoseState = {
  playerNear: string | null
  nearPlayer: string[]
  facing: string | null
  pan: number
  leaning: Lean[]
}
export type Staging = {
  before: string[]
  start: PoseState
  state: PoseState
  lens: number
  moves: Move[]
}

function requirePlan(ok: unknown): asserts ok {
  if (!ok) throw new TypeError('立绘走位记录不合法')
}
function record(value: unknown, size: number) {
  requirePlan(
    value && typeof value === 'object' && !Array.isArray(value) && Object.keys(value).length === size
  )
  return value as Record<string, unknown>
}
function person(value: unknown) {
  requirePlan(typeof value === 'string' && portraits.actors.has(value))
  return value
}
function roster(value: unknown) {
  requirePlan(
    Array.isArray(value) && value.length <= portraits.capacity && new Set(value).size === value.length
  )
  return value.map(person)
}
function leans(value: unknown): Lean[] {
  requirePlan(Array.isArray(value) && value.length <= portraits.capacity)
  const seen = new Set<string>()
  return value.map((entry) => {
    const item = record(entry, 2)
    requirePlan(Object.hasOwn(item, 'id') && Object.hasOwn(item, 'dir'))
    const id = person(item.id)
    const dir = item.dir
    requirePlan(!seen.has(id) && (dir === -1 || dir === 1))
    seen.add(id)
    return { id, dir }
  })
}
function state(value: unknown): PoseState {
  const s = record(value, 5)
  const pan = s.pan
  requirePlan((pan === 0 || pan === -8 || pan === 8) && (s.facing === null) === (pan === 0))
  return {
    playerNear: s.playerNear === null ? null : person(s.playerNear),
    nearPlayer: roster(s.nearPlayer),
    facing: s.facing === null ? null : person(s.facing),
    pan,
    leaning: leans(s.leaning)
  }
}
function choice<T extends string>(value: unknown, allowed: readonly T[]): T {
  const result = allowed.find((entry) => entry === value)
  requirePlan(result)
  return result
}
function sameMembers(a: readonly string[], b: readonly string[]) {
  return a.length === b.length && a.every((id, index) => id === b[index])
}
function sameLeans(a: readonly Lean[], b: readonly Lean[]) {
  return a.length === b.length && a.every((entry, index) => entry.id === b[index].id && entry.dir === b[index].dir)
}

export function samePose(a: PoseState, b: PoseState) {
  return (
    a.playerNear === b.playerNear &&
    a.pan === b.pan &&
    a.facing === b.facing &&
    sameMembers(a.nearPlayer, b.nearPlayer) &&
    sameLeans(a.leaning, b.leaning)
  )
}
const player = '玩家'
function readMove(value: unknown): Move {
  const { p, op, who, to, side, evidence } = record(value, 6)
  requirePlan(typeof p === 'number' && Number.isSafeInteger(p) && p > 0)
  requirePlan(typeof evidence === 'string' && evidence && evidence.trim() === evidence && !/\p{Cs}/u.test(evidence))
  return {
    p,
    op: choice(op, operations),
    who: who === player ? player : person(who),
    to: to === null || to === player || to === '物件' ? to : person(to),
    side: choice(side, sides),
    evidence
  }
}

// The first page in a history window can lack a predecessor. Its own start
// is sufficient to check the transition, but never supplies a missing image.
export function readStaging(
  value: unknown,
  cast: readonly { id: string; x: number }[],
  cue: string,
  page?: number
) {
  if (value == null) {
    requirePlan(cue !== 'exchange')
    return undefined
  }
  const input = record(value, 5)
  const before = roster(input.before)
  const start = state(input.start)
  const end = state(input.state)
  const lens = input.lens
  requirePlan(
    typeof lens === 'number' &&
      Number.isInteger(lens) &&
      lens >= 0 &&
      lens <= portraits.capacity &&
      (lens === 0) === (cast.length === 0) &&
      Array.isArray(input.moves)
  )
  const moves = input.moves.map(readMove)
  const now = cast.map((a) => a.id)
  let next: PoseState = {
    ...start,
    nearPlayer: [...start.nearPlayer],
    leaning: start.leaning.map((l) => ({ ...l }))
  }
  for (let i = 0; i < moves.length; i++) {
    const { p, op, who, to, side, evidence } = moves[i]
    const active = now.includes(who)
    const prior = before.includes(who)
    const target = to !== null && to !== who && now.includes(to)
    const pair = prior && to !== null && to !== who && before.includes(to)
    requirePlan(p === (page ?? moves[0].p))
    for (let j = 0; j < i; j++) {
      const earlier = moves[j]
      const oppositeTurn =
        (earlier.op === 'turn' && op === 'turn_back') || (earlier.op === 'turn_back' && op === 'turn')
      const sameWhoConflict =
        earlier.who === who &&
        (earlier.op === op ||
          (earlier.op === 'toward' && op === 'back') ||
          (earlier.op === 'back' && op === 'toward') ||
          (earlier.op === 'enter' && op === 'enter_toward') ||
          (earlier.op === 'enter_toward' && op === 'enter') ||
          (earlier.op === 'enter_toward' && op === 'toward') ||
          (earlier.op === 'toward' && op === 'enter_toward') ||
          (earlier.op === 'enter_toward' && op === 'back') ||
          (earlier.op === 'back' && op === 'enter_toward') ||
          (postureOps.has(earlier.op) && postureOps.has(op)) ||
          (travelOps.has(earlier.op) &&
            travelOps.has(op) &&
            (earlier.evidence.includes(evidence) || evidence.includes(earlier.evidence))))
      const swapConflict =
        op === 'swap' &&
        earlier.op === 'swap' &&
        (earlier.to === who || earlier.to === to || earlier.who === to)
      requirePlan(!oppositeTurn && !sameWhoConflict && !swapConflict)
    }
    if (side !== 'auto' && op !== 'enter' && op !== 'enter_toward' && op !== 'exit')
      requirePlan((op === 'turn' || op === 'turn_back') && (side === 'left' || side === 'right'))
    switch (op) {
      case 'enter':
        requirePlan(who !== player && active && !prior && to === null)
        break
      case 'enter_toward':
        requirePlan(who !== player && active && !prior && to === player && !next.nearPlayer.includes(who))
        next.nearPlayer.push(who)
        break
      case 'exit':
        requirePlan(prior && !active && to === null)
        next.nearPlayer = next.nearPlayer.filter((n) => n !== who)
        next.leaning = next.leaning.filter((l) => l.id !== who)
        if (next.playerNear === who) next.playerNear = null
        if (next.facing === who) {
          next.facing = null
          next.pan = 0
        }
        break
      case 'join':
        requirePlan(active && target)
        break
      case 'join_before':
        requirePlan(pair && !(active && target))
        break
      case 'swap':
        requirePlan(active && target && pair)
        break
      case 'turn':
        requirePlan(who === player && target && next.facing !== to)
        next.facing = to
        next.pan = side === 'left' || (side === 'auto' && cast.find((a) => a.id === to)!.x < 50) ? 8 : -8
        break
      case 'turn_back':
        requirePlan(who === player && to && next.facing === to)
        next.facing = null
        next.pan = 0
        break
      case 'toward':
      case 'back':
        if (who === player) {
          requirePlan(to && (op === 'toward' ? target && !next.playerNear : next.playerNear === to))
          next.playerNear = op === 'toward' ? to : null
        } else {
          requirePlan(active && to === player && next.nearPlayer.includes(who) === (op === 'back'))
          if (op === 'back') next.nearPlayer = next.nearPlayer.filter((n) => n !== who)
          else next.nearPlayer.push(who)
        }
        break
      case 'straighten':
        requirePlan(active && to === null && next.leaning.some((l) => l.id === who))
        next.leaning = next.leaning.filter((l) => l.id !== who)
        break
      case 'lean':
      case 'lean_hold':
      case 'bow':
        requirePlan(
          active &&
            !next.leaning.some((l) => l.id === who) &&
            (target || to === null || to === player || to === '物件')
        )
        if (op === 'lean_hold') {
          const actorX = cast.find((a) => a.id === who)!.x
          const aim = (to !== null ? cast.find((a) => a.id === to)?.x : undefined) ?? 50
          const dir: -1 | 1 = actorX > aim ? -1 : 1
          next.leaning.push({ id: who, dir })
        }
    }
  }
  if (now.length === 0) {
    next = { playerNear: null, nearPlayer: [], facing: null, pan: 0, leaning: [] }
  }
  const enter = moves.some((m) => m.op === 'enter' || m.op === 'enter_toward')
  const exit = moves.some((m) => m.op === 'exit')
  const same = before.length === now.length && before.every((n) => now.includes(n))
  requirePlan(cue === (enter ? (exit ? 'exchange' : 'enter') : exit ? 'exit' : same ? 'hold' : 'cut'))
  requirePlan(samePose(next, end))
  return { before, start, state: end, lens, moves } satisfies Staging
}
