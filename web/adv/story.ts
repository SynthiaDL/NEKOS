// All external story data and asset references enter here.
import { framing, readExpression } from './direction.ts'
import { matchesTransition } from './background.ts'
export type { Transition } from './background.ts'

function requireField(ok: unknown, field: string): asserts ok {
  if (!ok) throw new TypeError('无效的故事字段 ' + field)
}

function label(value: unknown, field: string) {
  requireField(typeof value === 'string' && value.trim().length > 0, field)
  return value
}

function uniqueId(value: unknown, seen: Set<string>, field: string) {
  const id = label(value, field)
  requireField(!seen.has(id), field)
  seen.add(id)
  return id
}

function imageUrl(value: unknown, base: string) {
  const url = new URL(label(value, 'src'), base)
  requireField(['http:', 'https:'].includes(url.protocol) &&
    url.origin === new URL(base).origin && !url.username && !url.password, 'src')
  return url.href
}

function record(value: unknown): Record<string, unknown> {
  requireField(value && typeof value === 'object', 'object')
  return value as Record<string, unknown>
}

export function storyTitle(value: unknown) {
  return label(value, 'title')
}

export function readStory(input: unknown, base: string) {
  const story = record(input)
  const title = storyTitle(story.title)
  requireField(Array.isArray(story.pages) && story.pages.length, 'pages')
  const seen = new Set<string>()
  let previous: string | null | undefined
  const pages = story.pages.map((value: unknown) => {
    const p = record(value)
    const id = uniqueId(p?.id, seen, 'id')
    const { turn, player, text, silent, motion, origin } = p
    requireField(origin === undefined || origin === 'input' || origin === 'body', 'origin')
    requireField(typeof turn === 'number' && Number.isSafeInteger(turn) && turn >= 0, 'turn')
    requireField(typeof player === 'string', 'player')
    requireField(typeof silent === 'boolean', 'silent')
    requireField(typeof text === 'string' && (silent || text.trim()), 'text')
    const speaker = p.speaker === null ? null : label(p.speaker, 'speaker')
    requireField(motion === 'cut' || motion === 'step' || motion === 'slow' || motion === 'fade', 'motion')
    const background = p.background === null ? null : imageUrl(p.background, base)
    const transition = 'transition' in p ? p.transition : null
    requireField(matchesTransition(transition, previous, background), 'transition')
    previous = background
    requireField(Array.isArray(p.actors), 'actors')
    const ids = new Set<string>()
    const directed = 'camera' in p || 'cue' in p || 'action' in p || 'staging' in p
    const actors = p.actors.map((value: unknown) => {
      const actor = record(value)
      const id = uniqueId(actor?.id, ids, 'actor.id')
      const { x, focus } = actor
      requireField(typeof x === 'number' && Number.isFinite(x) && x >= 0 && x <= 100, 'actor.x')
      requireField(typeof focus === 'boolean', 'actor.focus')
      // Original full-canvas PNG previews do not require a director.
      const expression = !directed && !('expression' in actor) ? null :
        readExpression(actor.expression, {origin, speaker, silent, text}, id)
      return { id, src: imageUrl(actor.src, base), x, focus, expression }
    })
    const shot = directed ? framing(p.camera, p.cue, p.action, actors, p.staging) : undefined
    if (shot?.action) requireField(motion !== 'cut', 'motion')
    return { id, turn, player, speaker, text, silent, motion, background, actors, origin,
      ...('transition' in p ? {transition} : {}), ...shot } as const
  })
  return { title, pages }
}

export type Page = ReturnType<typeof readStory>['pages'][number]

// Sample between fixed endpoints so a skip always lands on the exact target.
export function actorTracks(previous: Page, page: Page) {
  const prev = new Map(previous.actors.map(a => [a.id, a]))
  const tracks = page.actors.map(actor => {
    const start = prev.get(actor.id)
    prev.delete(actor.id)
    return { actor, from: start?.x ?? actor.x, enter: !start, exit: false }
  })
  for (const actor of prev.values()) {
    tracks.unshift({ actor, from: actor.x, enter: false, exit: true })
  }
  return tracks
}

export function frameAt(track: ReturnType<typeof actorTracks>[number], progress: number) {
  const t = Math.min(1, Math.max(0, progress))
  const eased = t * t * (3 - 2 * t)
  return {
    x: t === 1 ? track.actor.x : track.from + (track.actor.x - track.from) * eased,
    opacity: track.enter ? t : track.exit ? 1 - t : 1
  }
}
