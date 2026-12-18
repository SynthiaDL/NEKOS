import { paragraphs } from './adv/paragraphs.ts'

// Decode Web service responses before publishing anything to subscribers.
function invalid(): never { throw new TypeError('Web 服务响应格式无效') }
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
export function snapshot(value: unknown) {
  const data = record(value)
  const last = record(data.last)
  const s = data.session === null ? null : record(data.session)
  const a = data.active === null ? null : record(data.active)
  return {
    version: text(data.version),
    last: {id: optional(last.id), status: optional(last.status), notice: optional(last.notice)},
    session: s && {...session(s), options: s.options === null ? [] :
      list(s.options, o => ({input: text(o.input), note: optional(o.note)}))},
    active: a && {id: text(a.id), phase: text(a.phase), seconds: count(a.seconds), cancel: flag(a.cancel)}
  }
}
export type Snapshot = ReturnType<typeof snapshot>

function background(value: unknown, privateAllowed: boolean) {
  if (value === null) return null
  const url = text(value)
  if (/^\/adv\/[a-z0-9-]+\.png$/.test(url)) return url
  if (privateAllowed && /^\/api\/adv\/[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(url)) return url
  return invalid()
}

export function historyPage(value: unknown, end: number) {
  const data = record(value)
  const before = count(data.before)
  const turns = list(data.turns, row => {
    const input = text(row.input)
    const body = text(row.body)
    const frames = row.backgrounds
    if (frames !== null && (!Array.isArray(frames) ||
        frames.length !== paragraphs(input).length + paragraphs(body).length)) invalid()
    return { turn: count(row.turn), input, time: text(row.time), body,
      backgrounds: frames === null ? null : frames.map(frame => background(frame, true)) }
  })
  if ((end > 0 && !turns.length) || before + turns.length !== end || turns.some((row, i) => row.turn !== before + i + 1)) invalid()
  return {before, opening: optional(data.opening), openingBackground: background(data.openingBackground, false), turns}
}
export type HistoryPage = ReturnType<typeof historyPage>

export function commandResult(value: unknown) {
  const data = record(value)
  return {
    accepted: optional(data.accepted), options: data.options != null && flag(data.options),
    notice: optional(data.notice), prefill: optional(data.prefill), text: optional(data.text),
    raw: data.raw != null && flag(data.raw),
    saves: data.saves == null ? null : list(data.saves, session),
    scenes: data.scenes == null ? null : list(data.scenes, s => ({id: text(s.id), title: text(s.title)}))
  }
}
export type Result = ReturnType<typeof commandResult>
