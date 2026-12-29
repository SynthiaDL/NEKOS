import type { Page } from './story.ts'
import type { BodyPose } from './emote.ts'
import type { Move, PoseState } from './staging.ts'

const FADE_MS = 1500
const ENTER_MIN_MS = 1200
const ENTER_MAX_MS = 2250
const ENTER_BASE_MS = 650
const ENTER_PER_CQW_MS = 14.5
const ENTER_TOWARD_MIN_H_MS = 1000
const ENTER_TOWARD_MAX_H_MS = 1550
const ENTER_TOWARD_BASE_H_MS = 580
const ENTER_TOWARD_PER_CQW_MS = 9.5
const ENTER_TOWARD_DEPTH_DELAY_RATIO = 0.3
const ENTER_TOWARD_DEPTH_MS = 820
const ENTER_TOWARD_FRONT_T = 0.55
const EXIT_DEPTH_MS = 420
const CLOSE_EXIT_WALK_DELAY_MS = 200
const CLOSE_EXIT_REAR_ZT = 0.85
const STAGGER_MS = 160
const OPPOSITE_EXIT_DELAY_MS = 160
const MAKE_ROOM_DELAY_MS = 260
const MAKE_ROOM_STAGGER_MS = 140
const MAKE_ROOM_MIN_MS = 680
const MAKE_ROOM_MAX_MS = 1150
const MAKE_ROOM_BASE_MS = 520
const MAKE_ROOM_PER_CQW_MS = 16
const SWAP_MIN_MS = 860
const SWAP_MAX_MS = 1560
const SWAP_BASE_MS = 680
const SWAP_PER_CQW_MS = 12
const JOIN_MIN_MS = 620
const JOIN_MAX_MS = 1300
const JOIN_BASE_MS = 500
const JOIN_PER_CQW_MS = 12
const JOIN_BEFORE_MIN_MS = 620
const JOIN_BEFORE_MAX_MS = 1200
const JOIN_BEFORE_BASE_MS = 480
const TOWARD_MS = 960
const BACK_MS = 860
const TURN_VIEW_MS = 620
const TURN_WIDE_VIEW_MS = 820
const TURN_ENTER_VIEW_DELAY_MS = 90
const GESTURE_HOLD_MS = 720
const GESTURE_LEAN_MS = 1350
const GESTURE_BOW_MS = 1400
const ACTION_MS = 400
const CENTER_X = 50
const BOTTOM_TRAVEL_DIST = 90
const OLD_JOIN_MAX_GAP = 17
const DEPTH_SCALE_BASE = 1
const DEPTH_SCALE_NEAR = 1.4
const DEPTH_SCALE_CAMERA_OTHER = 1.19
const DEPTH_SCALE_BOTH = 1.56

const clamp = (t: number) => Math.min(1, Math.max(0, t))
const clampRange = (v: number, min: number, max: number) => Math.min(max, Math.max(min, v))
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
function walkBob(t: number, steps: number, amplitude: number) {
  if (t <= 0 || t >= 1) return 0
  return amplitude * Math.sin(Math.PI * t) * Math.sin(Math.PI * steps * t) ** 2
}
// Steady entry cruise (max slope ~1.35x) decelerating softly to rest,
// avoiding an offscreen stall followed by a mid-screen speed surge.
function walkInPath(t: number) {
  t = clamp(t)
  const u = 1 - t
  return u * u * (1 + 0.8 * t)
}
function walkOutPath(t: number) {
  return walkInPath(1 - t)
}
function edge(move: Move, x: number) {
  // A portrait ends at the lower edge of the canvas. Do not expose it
  // by dropping that edge into view from above.
  if (move.side === 'bottom') return 0
  return move.side === 'left' || ((move.side === 'auto' || move.side === 'top') && x < CENTER_X) ? -1 : 1
}
function halfSpan(lens: number) {
  return lens <= 2 ? 38 : lens <= 5 ? 31 : 24
}
function travelDistance(move: Move, x: number, lens: number) {
  const side = edge(move, x)
  if (side === 0) return BOTTOM_TRAVEL_DIST
  return (side < 0 ? x : 100 - x) + halfSpan(lens)
}
function enterWalkMs(move: Move, x: number, lens: number) {
  return Math.round(clampRange(ENTER_BASE_MS + travelDistance(move, x, lens) * ENTER_PER_CQW_MS, ENTER_MIN_MS, ENTER_MAX_MS))
}
function enterTowardTiming(move: Move, x: number, lens: number) {
  const dist = travelDistance(move, x, lens)
  const hMs = Math.round(
    clampRange(ENTER_TOWARD_BASE_H_MS + dist * ENTER_TOWARD_PER_CQW_MS, ENTER_TOWARD_MIN_H_MS, ENTER_TOWARD_MAX_H_MS)
  )
  const depthDelay = Math.round(hMs * ENTER_TOWARD_DEPTH_DELAY_RATIO)
  const totalMs = Math.max(hMs, depthDelay + ENTER_TOWARD_DEPTH_MS)
  return { hMs, depthDelay, totalMs }
}
function makeRoomMs(dx: number) {
  return Math.round(clampRange(MAKE_ROOM_BASE_MS + dx * MAKE_ROOM_PER_CQW_MS, MAKE_ROOM_MIN_MS, MAKE_ROOM_MAX_MS))
}
function swapMs(dx: number) {
  return Math.round(clampRange(SWAP_BASE_MS + dx * SWAP_PER_CQW_MS, SWAP_MIN_MS, SWAP_MAX_MS))
}
function joinMs(dx: number) {
  return Math.round(clampRange(JOIN_BASE_MS + dx * JOIN_PER_CQW_MS, JOIN_MIN_MS, JOIN_MAX_MS))
}
function joinBeforeMs(dx: number) {
  return Math.round(clampRange(JOIN_BEFORE_BASE_MS + dx * JOIN_PER_CQW_MS, JOIN_BEFORE_MIN_MS, JOIN_BEFORE_MAX_MS))
}
function gestureMs(op: Move['op']) {
  switch (op) {
    case 'lean':
      return GESTURE_LEAN_MS
    case 'bow':
      return GESTURE_BOW_MS
    case 'lean_hold':
    case 'straighten':
      return GESTURE_HOLD_MS
    default:
      return 0
  }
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

const durations = { cut: 0, step: ACTION_MS, slow: 760, fade: 350 }
const fades = {
  door: { out: 320, hold: 0, in: 400 },
  travel: { out: 490, hold: 80, in: 630 },
  skip: { out: 740, hold: 320, in: 940 }
}

function curtainAt(transition: Page['transition'], start: number) {
  if (transition !== 'door' && transition !== 'travel' && transition !== 'skip') return
  const fade = fades[transition]
  const swap = start + fade.out
  const reveal = swap + fade.hold
  return {
    swap, reveal, end: reveal + fade.in,
    opacity: (ms: number) => ms < swap ? windowAt(ms, start, fade.out) : 1 - windowAt(ms, reveal, fade.in)
  }
}

export function choreography(previous: Page, page: Page) {
  const stage = page.staging
  if (!stage) return
  const { start, state, moves, lens } = stage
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
  const oldJoinDistance = (m: Move) => {
    const x0 = position(prior, m.who)!
    const target = position(prior, m.to!)!
    const delta = Math.abs(target - x0)
    return Math.max(0, delta - Math.min(OLD_JOIN_MAX_GAP, delta))
  }
  const pre = oldJoins.length ? Math.max(...oldJoins.map((m) => joinBeforeMs(oldJoinDistance(m)))) : 0
  const swapped = (id: string) => events.find((m) => m.op === 'swap' && (m.who === id || m.to === id))
  const join = (id: string) => events.find((m) => m.op === 'join' && m.who === id)
  const priorLens = prior.staging?.lens ?? prior.actors.length
  const changedLens = priorLens !== lens || (prior.camera === 'near') !== (page.camera === 'near')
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
  const moving = page.actors.filter(
    (a) => !reframed(a.id) && position(prior, a.id) !== undefined && position(prior, a.id) !== a.x
  )
  const crossingPass = (
    move: Move,
    targetX: number,
    path: number,
    refLens: number,
    roster: readonly { id: string; x: number }[]
  ) => {
    const dir = edge(move, targetX)
    if (dir === 0) return 0
    const crossed = roster.filter(
      (a) =>
        a.id !== move.who &&
        !enters.some((e) => e.who === a.id) &&
        !exits.some((e) => e.who === a.id) &&
        (dir > 0 ? a.x > targetX : a.x < targetX)
    )
    if (!crossed.length) return 0
    const offscreenX = dir > 0 ? 100 + halfSpan(refLens) : -halfSpan(refLens)
    const approxX = mix(targetX, offscreenX, path)
    if (dir > 0) {
      const boundary = Math.min(...crossed.map((a) => a.x))
      const clear = Math.min(12, (boundary - targetX) * 0.5)
      return approxX >= boundary - clear ? -1 : 0
    }
    const boundary = Math.max(...crossed.map((a) => a.x))
    const clear = Math.min(12, (targetX - boundary) * 0.5)
    return approxX <= boundary + clear ? -1 : 0
  }
  const exitWalk = (m: Move) => enterWalkMs(m, position(prior, m.who)!, priorLens)
  const exitTotal = (m: Move) => (start.nearPlayer.includes(m.who) ? CLOSE_EXIT_WALK_DELAY_MS : 0) + exitWalk(m)
  const exitTime = exits.length ? Math.max(...exits.map((m, idx) => idx * STAGGER_MS + exitTotal(m))) : 0
  // Finish the old shot's explicit blocking before darkening it. A fully
  // covered regroup needs no second pair of portrait fades.
  const curtain = previous !== page ? curtainAt(page.transition, pre + exitTime) : undefined
  const outEnd = curtain?.swap ?? pre + (oldFade ? FADE_MS : 0)
  const bodyStart = curtain?.end ?? outEnd + (newFade ? FADE_MS : 0)
  const enterStart = (m: Move) => {
    if (curtain) return curtain.end
    const side = edge(m, position(page, m.who)!)
    const exitWait = exits.some((x) => edge(x, position(prior, x.who)!) === side)
      ? exitTime
      : exits.length
        ? OPPOSITE_EXIT_DELAY_MS
        : 0
    return Math.max(pre + exitWait, outEnd)
  }
  const arrive = (m: Move) => enterStart(m) + enters.indexOf(m) * STAGGER_MS
  const enterLength = (m: Move) => {
    const x = position(page, m.who)!
    return m.op === 'enter_toward'
      ? enterTowardTiming(m, x, lens).totalMs
      : enterWalkMs(m, x, lens)
  }
  const enterEnd = Math.max(0, ...enters.map((m) => arrive(m) + enterLength(m)))
  const firstArrive = enters.length ? Math.min(...enters.map(arrive)) : bodyStart
  const lastStep =
    enters.length && moving.length
      ? Math.max(
          ...moving.map(
            (a, idx) =>
              firstArrive +
              MAKE_ROOM_DELAY_MS +
              idx * MAKE_ROOM_STAGGER_MS +
              makeRoomMs(Math.abs(a.x - position(prior, a.id)!))
          )
        )
      : 0
  const pathsEnd = Math.max(bodyStart, enterEnd, pre + exitTime, lastStep)
  const turnViewMs = Math.abs(state.pan - start.pan) > 8 ? TURN_WIDE_VIEW_MS : TURN_VIEW_MS
  const moveTime = Math.max(
    0,
    ...events.map((m) => {
      switch (m.op) {
        case 'swap':
          return swapMs(Math.abs(position(page, m.who)! - position(prior, m.who)!))
        case 'join':
          return position(prior, m.who) !== undefined && position(prior, m.to!) !== undefined
            ? joinMs(Math.abs(position(page, m.who)! - position(prior, m.who)!))
            : 0
        case 'toward':
          return TOWARD_MS
        case 'back':
          return BACK_MS
        case 'turn':
        case 'turn_back':
          return turnViewMs + (enters.length ? TURN_ENTER_VIEW_DELAY_MS : 0)
        default:
          return 0
      }
    })
  )
  const gestureTotalMs = Math.max(0, ...events.map((m) => gestureMs(m.op)))
  const moveStart = enters.length && moveTime && !turn ? pathsEnd : bodyStart
  const gestureStart = Math.max(pathsEnd, moveStart + moveTime)
  const duration = Math.max(
    gestureStart + gestureTotalMs,
    replace && !curtain ? FADE_MS : 0,
    page.action ? (curtain?.end ?? 0) + ACTION_MS : 0
  )
  const playerStep = events.some((m) => m.who === '玩家' && (m.op === 'toward' || m.op === 'back'))
  function view(ms: number) {
    if (first || ms >= duration) {
      return { pan: state.pan, zoom: state.playerNear ? 1 : 0 }
    }
    const panProgress = curtain && !turn ? Number(ms >= curtain.swap) : windowAt(
      ms,
      moveStart + (turn && enters.length ? TURN_ENTER_VIEW_DELAY_MS : 0),
      turnViewMs
    )
    const zoomProgress = curtain && !playerStep ? Number(ms >= curtain.swap) :
      windowAt(ms, moveStart, state.playerNear ? TOWARD_MS : BACK_MS)
    return {
      pan: mix(start.pan, state.pan, panProgress),
      zoom: mix(start.playerNear ? 1 : 0, state.playerNear ? 1 : 0, zoomProgress)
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
      const { hMs, totalMs } = enterTowardTiming(enter, x, lens)
      side = edge(enter, x)
      const tH = clamp((ms - startMs) / hMs)
      const tAll = clamp((ms - startMs) / totalMs)
      path = walkInPath(tH)
      dip = walkBob(tAll, 3, 0.85)
      pass = tH < ENTER_TOWARD_FRONT_T ? -1 : 0
    } else if (enter) {
      const startMs = arrive(enter)
      const dur = enterWalkMs(enter, x, lens)
      side = edge(enter, x)
      const t = clamp((ms - startMs) / dur)
      path = walkInPath(t)
      const steps = Math.max(2, Math.round(dur / 520))
      dip = walkBob(t, steps, 0.85)
      pass = crossingPass(enter, x, path, lens, page.actors)
    } else if (exit) {
      const startMs = pre + exits.indexOf(exit) * STAGGER_MS
      const closeExit = start.nearPlayer.includes(id)
      const walkStart = startMs + (closeExit ? CLOSE_EXIT_WALK_DELAY_MS : 0)
      const walkDur = exitWalk(exit)
      side = edge(exit, x)
      const t = clamp((ms - walkStart) / walkDur)
      path = walkOutPath(t)
      const steps = Math.max(2, Math.round(walkDur / 520))
      dip = walkBob(t, steps, 0.85)
      pass = t === 0 ? 0 : crossingPass(exit, x, path, priorLens, prior.actors)
    } else if (from === undefined || to === undefined || (reframed(id) && !(curtain && (swap || partner)))) {
      opacity = curtain
        ? Number(old ? ms < curtain.swap : ms >= curtain.swap)
        : old ? 1 - windowAt(ms, pre, FADE_MS) : windowAt(ms, outEnd, FADE_MS)
    } else if (swap) {
      const rear = swap.to === id
      const dx = Math.abs(x1 - x0)
      const dur = swapMs(dx)
      const t = clamp((ms - moveStart) / dur)
      const step = windowAt(t, rear ? 0.2 : 0.08, rear ? 0.72 : 0.74)
      x = mix(x0, x1, step)
      const crossing = pulse(t, 0.23, 0.73)
      const steps = Math.max(2, Math.round(dx / 18))
      pass = (rear ? -1 : 1) * crossing
      dip = (rear ? -1 : 1) * 0.55 * crossing + walkBob(step, steps, 0.72)
      pose.body_LR = Math.sign(x1 - x0) * 14 * crossing
    } else if (x0 !== x1) {
      const n = moving.findIndex((a) => a.id === id)
      const dx = Math.abs(x1 - x0)
      const t =
        ms >= duration
          ? 1
          : partner
            ? clamp((ms - moveStart) / joinMs(dx))
            : clamp(
                (ms - firstArrive - MAKE_ROOM_DELAY_MS - Math.max(0, n) * MAKE_ROOM_STAGGER_MS) /
                  makeRoomMs(dx)
              )
      const waist = smooth((t - 0.08) / 0.92)
      const head = smooth(t / 0.88)
      x = mix(x0, x1, waist)
      tilt = Math.sign(x1 - x0) * (head - waist) * 3.5
      const steps = partner ? Math.max(1, Math.round(dx / 16)) : dx >= 22 ? 2 : 1
      dip = walkBob(partner ? waist : t, steps, partner ? 0.78 : 0.72)
      pose.body_slant = tilt * 2.5
      if (partner) pose.head_LR = Math.sign(x1 - x0) * 14 * pulse(t, 0.16, 0.65)
    }
    const oldJoin = oldJoins.find((m) => m.who === id)
    if (oldJoin && old) {
      const target = position(prior, oldJoin.to!)!
      const gap = Math.min(OLD_JOIN_MAX_GAP, Math.abs(target - x0))
      x = mix(x0, target - Math.sign(target - x0) * gap, windowAt(ms, 0, pre))
    }
    const z0 = depth(start, id),
      z1 = depth(state, id)
    const actorStep = events.some((m) => m.who === id && (m.op === 'toward' || m.op === 'back'))
    const zt =
      first || ms >= duration
        ? 1
        : enter?.op === 'enter_toward'
          ? windowAt(
              ms,
              arrive(enter) + enterTowardTiming(enter, x, lens).depthDelay,
              ENTER_TOWARD_DEPTH_MS
            )
          : exit
            ? windowAt(ms, pre + exits.indexOf(exit) * STAGGER_MS, EXIT_DEPTH_MS)
            : curtain && !actorStep && !playerStep
              ? Number(ms >= curtain.swap)
              : windowAt(ms, moveStart, z0.scale > z1.scale ? BACK_MS : TOWARD_MS)
    if (actorStep) dip += walkBob(zt, 2, 0.75)
    const scale = mix(z0.scale, z1.scale, zt) * (swap ? 1 + 0.07 * pass : 1)
    const rank = zt === 0 ? z0.rank : zt === 1 ? z1.rank : Math.max(z0.rank, z1.rank)
    const layer = pass < 0 && (!exit || zt >= CLOSE_EXIT_REAR_ZT) ? -1 : pass > 0 ? 20 : rank
    const startLean = start.leaning.find((l) => l.id === id)
    const endLean = state.leaning.find((l) => l.id === id)
    const gesture = events.find(
      (m) => m.who === id && ['lean', 'bow', 'lean_hold', 'straighten'].includes(m.op)
    )
    const gDur = gesture ? gestureMs(gesture.op) : GESTURE_HOLD_MS
    const g = first || ms >= duration ? 1 : curtain && !gesture ? Number(ms >= curtain.swap) :
      clamp((ms - gestureStart) / gDur)
    const bow = gesture?.op === 'bow'
    const lean =
      gesture?.op === 'lean'
        ? pulse(g, 0.34, 0.64)
        : bow
          ? pulse(g, 0.38, 0.6)
          : exit
            ? mix(startLean ? 1 : 0, 0, zt)
            : mix(startLean ? 1 : 0, endLean ? 1 : 0, smooth(g))
    const gaze = bow ? pulse(g, 0.28, 0.56) : lean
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
      dip += (bow ? 3.8 : 2.1) * lean
    }
    const pitch = lean * (bow ? 18 : 13)
    const blend = curtain ? Number(ms >= curtain.swap) : windowAt(ms, 0, FADE_MS)
    return { x, old, opacity, tilt, dip, scale, layer, side, path, pose, pitch, blend, ...view(ms) }
  }
  return { duration, view, sample, first, curtain }
}

// The stage and the typewriter share one elapsed time, but every track has
// its own end. In particular a long change in light must not stretch a step.
export function pageTiming(previous: Page, page: Page) {
  const transition = previous === page ? undefined : page.transition
  const plan = choreography(previous, page)
  const legacy = previous === page && !page.action ? 0 : durations[page.motion]
  const curtain = plan ? plan.curtain : curtainAt(transition, page.cue === 'exit' ? legacy : 0)
  const actionStart = curtain?.end ?? 0
  const cross = transition === 'gradual' ? 1600 : transition === 'light' ? 200 : 0
  const actorDuration = plan?.duration ?? (curtain
    ? actionStart + (page.cue === 'enter' || page.action ? legacy : 0)
    : legacy)
  const duration = Math.max(cross, actorDuration)
  const reactionStart = curtain?.reveal ?? 0
  const continuousLine = transition !== 'skip' && (!page.speaker || page.origin === 'input')
  const lineStart = continuousLine ? 0 : reactionStart
  function sample(fraction: number) {
    const elapsed = duration * clamp(fraction)
    const ms = Math.min(elapsed, actorDuration)
    const target = !curtain || elapsed >= curtain.swap
    const black = curtain?.opacity(elapsed) ?? 0
    const blend = cross ? smooth(elapsed / cross) :
      !transition && page.motion === 'fade' ? fraction : Number(target)
    const liftMs = elapsed - actionStart
    const liftProgress = !plan && !transition ? fraction : clamp(liftMs / ACTION_MS)
    // Old directed pages describe an entrance or exit as a single cue.
    // All other legacy changes land at the covered cut.
    let progress = actorDuration ? ms / actorDuration : duration ? 1 : fraction
    if (!plan && curtain) {
      if (legacy && page.cue === 'exit') progress = clamp(elapsed / legacy)
      else if (legacy && page.cue === 'enter') progress = clamp((elapsed - actionStart) / legacy)
      else progress = Number(target)
    }
    return {ms, progress, liftMs, liftProgress, black, target, blend}
  }
  return {previous, plan, duration, actorDuration, transition, blackout: !!curtain, lineStart, reactionStart, sample}
}
