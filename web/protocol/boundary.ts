import {samePose,type Staging} from '../adv/staging.ts'
import { paragraphs } from '../adv/paragraphs.ts'
import { catalogId, matchesTransition } from '../adv/background.ts'
import { framing, readExpression } from '../adv/direction.ts'
import { bodyLine, inputLine } from '../adv/line.ts'

// Decode Web service responses before publishing anything to subscribers.
export class InvalidResponse extends TypeError {}
function invalid(): never { throw new InvalidResponse('页面与主机返回的数据不匹配。请核对版本后重新连接。') }
function record(value: unknown) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) invalid()
  return value as Record<string, unknown>
}
function text(value: unknown) { return typeof value === 'string' ? value : invalid() }
function optional(value: unknown) { return value == null ? null : text(value) }
function flag(value: unknown) { return typeof value === 'boolean' ? value : invalid() }
function count(value: unknown) {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : invalid()
}
function list<T>(value: unknown, read: (row: Record<string, unknown>) => T): T[] {
  if (!Array.isArray(value)) invalid()
  return value.map(row => read(record(row)))
}

function session(row: Record<string, unknown>) {
  return { id: text(row.id), scene: optional(row.scene), player: optional(row.player),
    count: count(row.count), time: text(row.time) }
}

function save(row: Record<string, unknown>) {
  const item = session(row)
  const parent = row.parent === null ? null : text(row.parent)
  const forkTurn = row.forkTurn === null ? null : count(row.forkTurn)
  if ((parent === null) !== (forkTurn === null) || (forkTurn !== null && forkTurn > item.count)) invalid()
  return {...item, parent, forkTurn}
}

function outcome(value: unknown) {
  if (value === 'completed' || value === 'failed' || value === 'cancelled') return value
  return invalid()
}
function receipt(value: unknown, requestId?: string) {
  if (value === null) return null
  const row = record(value)
  const id = text(row.id)
  if (id !== requestId) invalid()
  const status = row.status === 'active' ? 'active' as const : outcome(row.status)
  if ('retryOf' in row) {
    const retryOf = label(row.retryOf)
    if (status !== 'completed' || retryOf === id) invalid()
    return {id, status, retryOf}
  }
  return {id, status}
}
function retry(value: unknown) {
  if (value === null) return null
  const row = record(value)
  const kind = row.kind
  if (kind !== 'turn' && kind !== 'options') invalid()
  return {kind, input: text(row.input), origin: row.origin === null ? null : label(row.origin)} as const
}
export function snapshot(value: unknown, requestId?: string) {
  const data = record(value)
  const result = record(data.last)
  const last = {id: optional(result.id), status: result.status == null ? null : outcome(result.status),
    notice: optional(result.notice)}
  if ((last.id === null) !== (last.status === null)) invalid()
  const s = data.session === null ? null : record(data.session)
  const a = data.active === null ? null : record(data.active)
  if (!Array.isArray(data.roster)) invalid()
  const active = a && {id: text(a.id), phase: text(a.phase), seconds: count(a.seconds),
    cancel: flag(a.cancel), cancelling: flag(a.cancelling)}
  const checked = receipt(data.receipt, requestId)
  if (active?.cancel && active.cancelling) invalid()
  if (requestId && (checked?.status === 'active') !== (active?.id === requestId)) invalid()
  if (requestId && last.id === requestId && checked?.status !== last.status) invalid()
  const seen = new Set<string>()
  function privateUrl(value: unknown) {
    const src = text(value)
    if (!s || !privateBackground.test(src) || seen.has(src)) invalid()
    seen.add(src)
    return src
  }
  const readyBackgrounds = list(data.readyBackgrounds, entry => ({
    src: privateUrl(entry.src), predicted: flag(entry.predicted)
  }))
  if (!Array.isArray(data.pendingBackgrounds)) invalid()
  const pendingBackgrounds = data.pendingBackgrounds.map(privateUrl)
  return {
    version: text(data.version), last, readyBackgrounds, pendingBackgrounds,
    session: s && {...session(s), options: s.options === null ? [] :
      list(s.options, o => ({input: text(o.input), note: optional(o.note)}))},
    active, receipt: checked, retry: retry(data.retry), roster: data.roster.map(text)
  }
}
export type Snapshot = ReturnType<typeof snapshot>
export type BackgroundState = Pick<Snapshot, 'readyBackgrounds' | 'pendingBackgrounds'>

const privateBackground = /^\/api\/adv\/[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/
function background(value: unknown, privateAllowed: boolean) {
  if (value === null) return null
  const url = text(value)
  if (catalogId(/^\/adv\/(.+)\.png$/.exec(url)?.[1])) return url
  if (privateAllowed && privateBackground.test(url)) return url
  return invalid()
}

function direction(input: unknown, player: string[], body: string[]) {
  if (input === null) return null
  if (!Array.isArray(input) || input.length !== player.length + body.length) invalid()
  let legacy: boolean | undefined
  let previous: {staging?: Staging, actors: {id:string}[]} | undefined
  return input.map((value: unknown, index) => {
    const f = record(value)
    if (!Object.hasOwn(f, 'staging') || f.staging === undefined) invalid()
    const line = index < player.length ? inputLine(player[index]) : bodyLine(body[index - player.length])
    const actors = list(f.actors, a => {
      const id = text(a.id)
      return { id, x: count(a.x), focus: flag(a.focus), expression: readExpression(a.expression, line, id) }
    })
    for (const actor of actors) {
      legacy ??= actor.expression === null
      if (legacy !== (actor.expression === null)) invalid()
    }
    const result = { actors, ...framing(f.camera, f.cue, f.action, actors, f.staging, index+1) }
    const plan = result.staging
    if (previous && !!previous.staging !== !!plan) invalid()
    if (plan) {
      const raw = index < player.length ? player[index] : body[index-player.length]
      if (plan.moves.some(({evidence}) => !raw.includes(evidence) || raw.indexOf(evidence) !== raw.lastIndexOf(evidence))) invalid()
      if (previous && (!samePose(previous.staging!.state, plan.start) ||
          previous.actors.length !== plan.before.length ||
          previous.actors.some((actor,i) => actor.id !== plan.before[i]))) invalid()
    }
    previous=result
    return result
  })
}

function fixedAssets(value: unknown) {
  const row = record(value)
  if (!Array.isArray(row.backgrounds)) invalid()
  const backgrounds = row.backgrounds.map(item => background(item, false) ?? invalid())
  if (new Set(backgrounds).size !== backgrounds.length) invalid()
  return {backgrounds, portraits: flag(row.portraits)}
}

export function historyPage(value: unknown, end: number) {
  const data = record(value)
  const before = count(data.before)
  const openingBackground = background(data.openingBackground, false)
  let previous: string | null | undefined = before === 0 ? openingBackground : undefined
  const turns = list(data.turns, row => {
    const input = text(row.input)
    const body = text(row.body)
    const frames = row.backgrounds, changes = row.transitions
    const player = paragraphs(input), lines = paragraphs(body)
    const length = player.length + lines.length
    const turn = { turn: count(row.turn), input, time: text(row.time), body,
      ...('direction' in row ? { direction: direction(row.direction, player, lines) } : {}) }
    if (frames === null && changes === null) {
      previous = null
      return {...turn, backgrounds: null, transitions: null}
    }
    if (!Array.isArray(frames) || frames.length !== length ||
        !Array.isArray(changes) || changes.length !== length) invalid()
    const backgrounds = frames.map(frame => background(frame, true))
    const transitions = backgrounds.map((target, i) => {
      const change: unknown = changes[i]
      if (!matchesTransition(change, previous, target)) invalid()
      // A new turn in fixed-catalog mode can start without the outgoing private image.
      if (change === null && previous && target && previous !== target &&
          (i > 0 || !privateBackground.test(previous) || privateBackground.test(target))) invalid()
      previous = target
      return change
    })
    return {...turn, backgrounds, transitions}
  })
  if ((end > 0 && !turns.length) || before + turns.length !== end || turns.some((row, i) => row.turn !== before + i + 1)) invalid()
  const opening = optional(data.opening), openingTime = optional(data.openingTime)
  if (!!opening !== !!openingTime || (before > 0 && opening !== null)) invalid()
  return {before, opening, openingTime, openingBackground, turns,
    assets: fixedAssets(data.assets)}
}
export type HistoryPage = ReturnType<typeof historyPage>

function label(value: unknown) {
  const content = text(value)
  return content.trim() ? content : invalid()
}

function helpGroups(value: unknown) {
  const groups = list(value, group => {
    const entries = list(group.entries, item => ({
      command: label(item.command), description: label(item.description)
    }))
    if (!entries.length) invalid()
    return {title: label(group.title), entries}
  })
  return groups.length ? groups : invalid()
}

export function commandResult(value: unknown, requestId?: string) {
  const data = record(value)
  const duplicate = data.duplicate != null && flag(data.duplicate)
  const accepted = duplicate ? requestId ?? invalid() : optional(data.accepted)
  if (accepted !== null && requestId !== undefined && accepted !== requestId) invalid()
  const confirmTurn = data.confirmTurn !== undefined && flag(data.confirmTurn)
  const playerInput = data.playerInput == null ? null : label(data.playerInput)
  const help = data.help == null ? null : helpGroups(data.help)
  const result = [data.text, data.prefill, data.notice, data.saves, data.scenes].some(v => v != null)
  if (playerInput && (!accepted || duplicate || data.options || result || data.raw)) invalid()
  if (confirmTurn || help) {
    if (accepted !== null || result || (confirmTurn && help) || data.options || data.raw) invalid()
  } else if (!accepted && !result) invalid()
  return {
    accepted, confirmTurn, help, playerInput, options: data.options != null && flag(data.options),
    notice: optional(data.notice), prefill: optional(data.prefill), text: optional(data.text),
    raw: data.raw != null && flag(data.raw),
    saves: data.saves == null ? null : list(data.saves, save),
    scenes: data.scenes == null ? null : list(data.scenes, s => ({
      id: text(s.id), title: text(s.title), summary: text(s.summary)
    }))
  }
}
export type Result = ReturnType<typeof commandResult>

export function requestError(value: unknown) {
  if (value && typeof value === 'object' && 'error' in value && typeof value.error === 'string') return value.error
  return null
}
