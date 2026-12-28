import type { Page } from './story.ts'
import type { BodyPose } from './emote.ts'
import type { Move, PoseState } from './staging.ts'

const FADE_MS = 1500
const JOIN_BEFORE_MS = 720
const ENTER_MS = 680
const ENTER_TOWARD_MS = 1000
const ENTER_TOWARD_DEPTH_DELAY_MS = 320
const ENTER_TOWARD_DEPTH_MS = 680
const ENTER_TOWARD_FRONT_T = 0.55
const EXIT_MS = 680
const EXIT_DEPTH_MS = 160
const STAGGER_MS = 110
const OPPOSITE_EXIT_DELAY_MS = 120
const MAKE_ROOM_DELAY_MS = 110
const MAKE_ROOM_MS = 410
const MAKE_ROOM_STAGGER_MS = 115
const SWAP_MS = 1100
const JOIN_MS = 740
const TOWARD_MS = 760
const BACK_MS = 680
const TURN_MS = 530
const TURN_VIEW_MS = 440
const TURN_ENTER_VIEW_DELAY_MS = 90
const GESTURE_MS = 1100
const ACTION_MS = 400
const CENTER_X = 50
const OLD_JOIN_MAX_GAP = 17
const DEPTH_SCALE_BASE = 1
const DEPTH_SCALE_NEAR = 1.4
const DEPTH_SCALE_CAMERA_OTHER = 1.19
const DEPTH_SCALE_BOTH = 1.56

const clamp = (t: number) => Math.min(1, Math.max(0, t))
const mix = (a: number, b: number, t: number) => a + (b - a) * t
function smooth(t: number) {
  t = clamp(t)
  return t * t * (3 - 2 * t)
}
function windowAt(ms: number, start: number, length: number) {
  return smooth((ms - start) / length)
}
function pulse(t: number, peak: number, hold: number) {
  return smooth(t / peak) * (1 - smooth((t - hold) / (1 - hold)))
}
function edge(move: Move, x: number) {
  // A portrait ends at the lower edge of the canvas. Do not expose it
  // by dropping that edge into view from above.
  if (move.side === 'bottom') return 0
  return move.side === 'left' || ((move.side === 'auto' || move.side === 'top') && x < CENTER_X) ? -1 : 1
}
function position(page: Page, id: string) {
  return page.actors.find((actor) => actor.id === id)?.x
}
function depth(state: PoseState, id: string) {
  const near = state.nearPlayer.includes(id)
  const camera = state.playerNear
  return {
    scale: near
      ? camera
        ? DEPTH_SCALE_BOTH
        : DEPTH_SCALE_NEAR
      : camera === id
        ? DEPTH_SCALE_NEAR
        : camera
          ? DEPTH_SCALE_CAMERA_OTHER
          : DEPTH_SCALE_BASE,
    rank: near ? 2 + state.nearPlayer.indexOf(id) : 0
  }
}
const isEnter = (op: Move['op']) => op === 'enter' || op === 'enter_toward'

export function choreography(previous: Page, page: Page) {
  const stage = page.staging
  if (!stage) return
  const { start, state, moves } = stage
  const first =
    previous === page ||
    previous.actors.length !== stage.before.length ||
    previous.actors.some((a, i) => a.id !== stage.before[i])
  const prior = first ? page : previous
  const events = first ? [] : moves
  const enters = events.filter((m) => isEnter(m.op))
  const exits = events.filter((m) => m.op === 'exit')
  const turn = events.some((m) => m.op === 'turn' || m.op === 'turn_back')
  const oldJoins = events.filter((m) => m.op === 'join_before')
  const pre = oldJoins.length ? JOIN_BEFORE_MS : 0
  const swapped = (id: string) => events.find((m) => m.op === 'swap' && (m.who === id || m.to === id))
  const join = (id: string) => events.find((m) => m.op === 'join' && m.who === id)
  const priorLens = prior.staging?.lens ?? prior.actors.length
  const changedLens = priorLens !== stage.lens || (prior.camera === 'near') !== (page.camera === 'near')
  const reframed = (id: string) => {
    const x = position(prior, id),
      y = position(page, id)
    return (
      x !== undefined &&
      y !== undefined &&
      (changedLens ||
        oldJoins.some((m) => m.who === id) ||
        (x !== y && !enters.length && !swapped(id) && !join(id)))
    )
  }
  const oldFade = prior.actors.some(
    (a) => reframed(a.id) || (position(page, a.id) === undefined && !exits.some((m) => m.who === a.id))
  )
  const newFade = page.actors.some(
    (a) => reframed(a.id) || (position(prior, a.id) === undefined && !enters.some((m) => m.who === a.id))
  )
  const replace = page.actors.some((a) => prior.actors.some((b) => b.id === a.id && b.src !== a.src))
  const outEnd = pre + (oldFade ? FADE_MS : 0)
  const inEnd = outEnd + (newFade ? FADE_MS : 0)
  const bodyStart = inEnd
  const moving = page.actors.filter(
    (a) => !reframed(a.id) && position(prior, a.id) !== undefined && position(prior, a.id) !== a.x
  )
  const exitTime = exits.length ? EXIT_MS + (exits.length - 1) * STAGGER_MS : 0
  const enterStart = (m: Move) => {
    const side = edge(m, position(page, m.who)!)
    const exitWait = exits.some((x) => edge(x, position(prior, x.who)!) === side)
      ? exitTime
      : exits.length
        ? OPPOSITE_EXIT_DELAY_MS
        : 0
    return Math.max(pre + exitWait, outEnd)
  }
  const arrive = (m: Move) => enterStart(m) + enters.indexOf(m) * STAGGER_MS
  const enterLength = (m: Move) => (m.op === 'enter_toward' ? ENTER_TOWARD_MS : ENTER_MS)
  const enterEnd = Math.max(0, ...enters.map((m) => arrive(m) + enterLength(m)))
  const firstArrive = enters.length ? Math.min(...enters.map(arrive)) : bodyStart
  const lastStep =
    enters.length && moving.length
      ? firstArrive + MAKE_ROOM_DELAY_MS + MAKE_ROOM_MS + (moving.length - 1) * MAKE_ROOM_STAGGER_MS
      : 0
  const pathsEnd = Math.max(bodyStart, enterEnd, pre + exitTime, lastStep)
  const moveTime = Math.max(
    0,
    ...events.map((m) => {
      switch (m.op) {
        case 'swap':
          return SWAP_MS
        case 'join':
          return position(prior, m.who) !== undefined && position(prior, m.to!) !== undefined ? JOIN_MS : 0
        case 'toward':
          return TOWARD_MS
        case 'back':
          return BACK_MS
        case 'turn':
        case 'turn_back':
          return TURN_MS
        default:
          return 0
      }
    })
  )
  const hasGesture = events.some((m) => ['lean', 'lean_hold', 'straighten', 'bow'].includes(m.op))
  const moveStart = enters.length && moveTime && !turn ? pathsEnd : bodyStart
  const gestureStart = Math.max(pathsEnd, moveStart + moveTime)
  const duration = Math.max(
    gestureStart + (hasGesture ? GESTURE_MS : 0),
    replace ? FADE_MS : 0,
    page.action ? ACTION_MS : 0
  )
  function view(ms: number) {
    const progress =
      first || ms >= duration
        ? 1
        : windowAt(
            ms,
            moveStart + (turn && enters.length ? TURN_ENTER_VIEW_DELAY_MS : 0),
            turn ? TURN_VIEW_MS : state.playerNear ? TOWARD_MS : BACK_MS
          )
    return {
      pan: mix(start.pan, state.pan, progress),
      zoom: mix(start.playerNear ? 1 : 0, state.playerNear ? 1 : 0, progress)
    }
  }
  function sample(id: string, ms: number) {
    const from = position(prior, id),
      to = position(page, id)
    const enter = enters.find((m) => m.who === id),
      exit = exits.find((m) => m.who === id)
    const swap = swapped(id),
      partner = join(id)
    const old = to === undefined || (reframed(id) && ms < outEnd)
    const x0 = from ?? to!,
      x1 = to ?? from!
    let x = old ? x0 : x1
    let path = 0,
      side = 0,
      tilt = 0,
      dip = 0,
      pass = 0,
      opacity = 1
    const pose: BodyPose = {}
    if (enter?.op === 'enter_toward') {
      const startMs = arrive(enter)
      side = edge(enter, x)
      const tH = clamp((ms - startMs) / ENTER_MS)
      const tAll = clamp((ms - startMs) / ENTER_TOWARD_MS)
      path = (1 - tH) ** 2.6
      dip = tAll === 0 || tAll === 1 ? 0 : 0.55 * Math.sin(Math.PI * 3 * tAll) ** 2 * (1 - 0.35 * tAll)
      pass = tH < ENTER_TOWARD_FRONT_T ? -1 : 0
    } else if (enter || exit) {
      const move = (enter ?? exit)!
      side = edge(move, x)
      const t = enter
        ? clamp((ms - arrive(enter)) / ENTER_MS)
        : clamp((ms - pre - exits.indexOf(move) * STAGGER_MS) / EXIT_MS)
      const closeExit = exit && start.nearPlayer.includes(id)
      path = enter ? (1 - t) ** 2.6 : clamp((t - (closeExit ? 0.24 : 0)) / (closeExit ? 0.76 : 1)) ** 2.2
      dip = t === 0 || t === 1 ? 0 : 0.52 * Math.sin(Math.PI * 2 * t) ** 2
      pass = enter ? (t < 1 ? -1 : 0) : t === 0 ? 0 : -1
    } else if (from === undefined || to === undefined || reframed(id)) {
      opacity = old ? 1 - windowAt(ms, pre, FADE_MS) : windowAt(ms, outEnd, FADE_MS)
    } else if (swap) {
      const rear = swap.to === id
      const t = clamp((ms - moveStart) / SWAP_MS)
      const step = windowAt(t, rear ? 0.22 : 0.09, rear ? 0.68 : 0.73)
      x = mix(x0, x1, step)
      const crossing = pulse(t, 0.23, 0.73)
      pass = (rear ? -1 : 1) * crossing
      dip = (rear ? -1 : 1) * 0.7 * crossing + 0.65 * Math.sin(step * 2 * Math.PI) ** 2
      pose.body_LR = Math.sign(x1 - x0) * 17 * crossing
    } else if (x0 !== x1) {
      const n = moving.findIndex((a) => a.id === id)
      const t =
        ms >= duration
          ? 1
          : partner
            ? clamp((ms - moveStart) / JOIN_MS)
            : clamp((ms - firstArrive - MAKE_ROOM_DELAY_MS - Math.max(0, n) * MAKE_ROOM_STAGGER_MS) / MAKE_ROOM_MS)
      const waist = smooth((t - 0.14) / 0.86)
      const head = smooth(t / 0.82)
      x = mix(x0, x1, waist)
      tilt = Math.sign(x1 - x0) * (head - waist) * 6
      dip = partner ? 0.85 * Math.sin(waist * 2 * Math.PI) ** 2 : Math.sin(Math.PI * t) ** 2
      pose.body_slant = tilt * 3
      if (partner) pose.head_LR = Math.sign(x1 - x0) * 18 * pulse(t, 0.16, 0.65)
    }
    const oldJoin = oldJoins.find((m) => m.who === id)
    if (oldJoin && old) {
      const target = position(prior, oldJoin.to!)!
      const gap = Math.min(OLD_JOIN_MAX_GAP, Math.abs(target - x0))
      x = mix(x0, target - Math.sign(target - x0) * gap, windowAt(ms, 0, pre))
    }
    const z0 = depth(start, id),
      z1 = depth(state, id)
    const zt =
      first || ms >= duration
        ? 1
        : enter?.op === 'enter_toward'
          ? windowAt(ms, arrive(enter) + ENTER_TOWARD_DEPTH_DELAY_MS, ENTER_TOWARD_DEPTH_MS)
          : exit
            ? windowAt(ms, pre + exits.indexOf(exit) * STAGGER_MS, EXIT_DEPTH_MS)
            : windowAt(ms, moveStart, z0.scale > z1.scale ? BACK_MS : TOWARD_MS)
    const actorStep = events.some((m) => m.who === id && (m.op === 'toward' || m.op === 'back'))
    if (actorStep) dip += Math.sin(zt * 2 * Math.PI) ** 2 * (1.1 - 0.5 * zt)
    const scale = mix(z0.scale, z1.scale, zt) * (swap ? 1 + 0.07 * pass : 1)
    const rank = zt === 0 ? z0.rank : zt === 1 ? z1.rank : Math.max(z0.rank, z1.rank)
    const layer = pass < 0 && (!exit || zt === 1) ? -1 : pass > 0 ? 20 : rank
    const startLean = start.leaning.find((l) => l.id === id)
    const endLean = state.leaning.find((l) => l.id === id)
    const g = first || ms >= duration ? 1 : clamp((ms - gestureStart) / GESTURE_MS)
    const gesture = events.find(
      (m) => m.who === id && ['lean', 'bow', 'lean_hold', 'straighten'].includes(m.op)
    )
    const bow = gesture?.op === 'bow'
    const lean =
      gesture?.op === 'lean' || bow
        ? pulse(g, 0.38, 0.58)
        : exit
          ? mix(startLean ? 1 : 0, 0, zt)
          : mix(startLean ? 1 : 0, endLean ? 1 : 0, smooth(g * 1.6))
    const gaze = bow ? pulse(g, 0.28, 0.52) : lean
    if (lean || gaze) {
      pose.body_UD = (bow ? 30 : 24) * lean
      pose.head_UD = 22 * gaze
      pose.face_eye_UD = 18 * gaze
      if (!bow) {
        const dir =
          endLean?.dir ??
          startLean?.dir ??
          (x > (position(page, gesture?.to ?? '') ?? CENTER_X) ? -1 : 1)
        pose.body_slant = dir * 8 * lean
        pose.head_LR = dir * 12 * gaze
        tilt += dir * 3 * lean
      }
      dip += (bow ? 4.5 : 2.4) * lean
    }
    const pitch = lean * (bow ? 24 : 16)
    const blend = windowAt(ms, 0, FADE_MS)
    return { x, old, opacity, tilt, dip, scale, layer, side, path, pose, pitch, blend, ...view(ms) }
  }
  return { duration, view, sample, first }
}
