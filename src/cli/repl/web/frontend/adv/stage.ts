import { actorTracks, frameAt, type Page } from './story.ts'
import { portraits } from './portraits.ts'
import type { IdleStage } from './idle.ts'
import type { BackgroundState } from '../boundary.ts'
import { decoding, image, imageNode, release, sourceOf, type ImagePool } from './images.ts'

export type StageImages = {
  pool?: ImagePool
  upcoming: Map<string, HTMLImageElement>
  lastPublic?: HTMLImageElement
  ready?: Set<string>
  pending?: Set<string>
}

const lookahead = 4
function images(art: HTMLElement) {
  return Array.from(art.children, el => (el.firstElementChild ?? el) as HTMLImageElement)
}

export function releaseImages(preload: StageImages, art?: HTMLElement) {
  if (art) for (const el of images(art)) release(el)
  for (const el of preload.upcoming.values()) {
    if (el.hidden && !el.dataset.failed) el.removeAttribute('src')
    release(el)
  }
  if (preload.lastPublic) release(preload.lastPublic)
  preload.upcoming.clear()
  preload.ready = undefined
  preload.pending = undefined
  preload.lastPublic = undefined
}

// A pending background has a stage node but no network request. Only touch
// the current node; a ready offscreen image goes through the normal pool.
export function syncBackgrounds(art: HTMLElement, preload: StageImages, state: BackgroundState) {
  const pool = preload.pool
  if (!pool) return
  const absolute = (src: string) => new URL(src, document.baseURI).href
  const ready = new Set(state.readyBackgrounds.map(row => absolute(row.src)))
  const pending = new Set(state.pendingBackgrounds.map(absolute))
  const current = images(art)
  const previousReady = preload.ready
  const previousPending = preload.pending
  preload.ready = ready
  preload.pending = pending
  pool.ready(ready, new Set(current.map(sourceOf)))
  for (const el of current) {
    if (!el.hidden || !el.classList.contains('adv-bg')) continue
    const src = sourceOf(el)
    if (pending.has(src)) {
      delete el.dataset.failed
      const inflight = decoding.get(el)
      if (inflight) void inflight.then(() => {
        if (decoding.get(el) === inflight && el.parentElement === art && preload.pending?.has(src)) {
          delete el.dataset.failed
        }
      })
    } else if (ready.has(src)) {
      if (previousPending?.has(src) || (el.dataset.failed && !previousReady?.has(src))) {
        pool.loadInto(el, src)
      } else if (!previousReady?.has(src)) {
        const inflight = decoding.get(el)
        if (inflight) void inflight.then(() => {
          if (decoding.get(el) === inflight && el.dataset.failed &&
              el.parentElement === art && preload.ready?.has(src)) {
            pool.loadInto(el, src)
          }
        })
      }
    } else if (previousPending?.has(src)) {
      el.dataset.failed = 'yes'
    }
  }
}

export function renderStage(art: HTMLElement, previous: Page, page: Page, preload: StageImages, animation?: IdleStage) {
  // Keep a decoded node when two adjacent pages use the same asset, even
  // when the HTTP server sends Cache-Control: no-store.
  const old = images(art)
  const previousLastPublic = preload.lastPublic
  const current = new Map(old.filter(el => !el.dataset.failed).map(el => [sourceOf(el), el]))
  const kept = new Set<HTMLImageElement>()
  function take(src: string, cls: string) {
    const pending = preload.lastPublic && sourceOf(preload.lastPublic) === src ? preload.lastPublic : preload.upcoming.get(src)
    const el = current.get(src) ?? (pending?.dataset.failed ? undefined : pending) ??
      (preload.pending?.has(src) ? imageNode(src) : preload.pool?.get(src) ?? image(src))
    current.delete(src)
    preload.upcoming.delete(src)
    if (el === preload.lastPublic) preload.lastPublic = undefined
    el.className = cls
    el.style.opacity = '1'
    kept.add(el)
    return el
  }
  const layer = document.createDocumentFragment()
  const changed = previous.background !== page.background
  const bg = page.background ? take(page.background, 'adv-bg') : null
  if (bg) bg.dataset.camera = page.camera ?? 'full'
  // Never carry a private location across a scene change, even during a slow load.
  const displayed = old.reverse().find(el => el.classList.contains('adv-bg') && !el.hidden)
  const outgoing = displayed && !displayed.dataset.private && displayed !== bg ? displayed : null
  const from = !bg?.dataset.private && outgoing && (bg || page.motion === 'fade')
    ? take(sourceOf(outgoing), 'adv-bg adv-out') : null
  // Back and A → B → A can reuse this node after the transition removes it.
  if (outgoing) preload.lastPublic = outgoing
  if (preload.lastPublic) kept.add(preload.lastPublic)
  if (from) layer.append(from)
  if (bg) layer.append(bg)
  // A new shot cuts away from the old group. Only a physical exit travels off screen.
  const before = page.cue === 'cut' ? page : previous
  const currentShot = portraits.shot(page.camera, page.actors)
  const lastShot = before === page ? currentShot : portraits.shot(before.camera, before.actors)
  const actors = actorTracks(before, page).map(track => {
    const img = take(track.actor.src, 'adv-actor')
    const el = animation?.actor(track.actor.id, img, track.exit) ?? img
    el.dataset.actor = track.actor.id
    const frame = track.exit ? before : page
    const shot = track.exit ? lastShot : currentShot
    el.dataset.camera = frame.camera ?? 'full'
    el.dataset.count = String(frame.actors.length)
    el.style.zIndex = frame.camera === 'group' ? String(portraits.actors.get(track.actor.id)!.groupLayer) : ''
    if (shot) {
      el.style.setProperty('--canvas-height', String(portraits.canvas.height))
      el.style.setProperty('--anchor', String(shot.anchorY))
      el.style.setProperty('--crop', String(shot.crop))
      el.style.setProperty('--headroom', shot.headroom)
      el.style.setProperty('--max-height', shot.maxHeightCqw + 'cqw')
      if (shot.pair) {
        el.style.setProperty('--chin', String(portraits.pair.chinY))
        el.style.setProperty('--clearance', portraits.pair.clearancePx + 'px')
      }
    }
    layer.append(el)
    return { el, img, track, pair: shot?.pair }
  })
  art.replaceChildren(layer)
  for (const el of old) if (!kept.has(el)) release(el)
  if (previousLastPublic && !kept.has(previousLastPublic)) release(previousLastPublic)
  // Playback assigns the current text-dependent targets before the first
  // paint, including on jumps and bookmark restores.
  let first = true
  let liftPending = !!animation && page.action === 'lift'
  let wasRestoring = false
  let modelLift = false
  return (progress: number, restoring = false, paused = false) => {
    wasRestoring ||= restoring
    const active = !paused && !document.hidden && art.offsetWidth !== 0
    if (first || (liftPending && (progress >= 1 || active))) {
      first = false
      animation?.sync()
      // Settle entry expressions before starting a parallel main timeline.
      // Wait for an active stage before choosing; once chosen, commit to one
      // path for the page even if the model arrives mid-jump.
      if (liftPending) {
        if (progress >= 1) {
          liftPending = false
          modelLift = false
        } else if (active) {
          liftPending = false
          const target = page.actors.find(a => a.focus)!
          modelLift = wasRestoring ? animation!.canPresent(target.id) :
            animation!.startLift(target.id)
        }
      }
    }
    if (from) {
      if (progress >= 1 && (!bg || !bg.hidden || bg.dataset.failed === 'yes')) from.remove()
      else if (!bg) from.style.opacity = String(1 - progress)
    }
    if (changed && bg && page.motion === 'fade') bg.style.opacity = String(progress)
    const phase = progress === 0 || progress === 1 ? 0 : Math.sin(Math.PI * progress) ** 2
    for (const { el, img, track, pair } of actors) {
      const { x, opacity } = frameAt(track, progress)
      // Keep the pair inside the central 16:9 area on wide phones.
      el.style.left = pair ? 'calc(50% + ' + (x - 50) + ' * min(1cqw, 16cqh / 9))' : x + '%'
      el.style.opacity = String(opacity)
      const side = track.actor.x < 50 ? -1 : 1
      // Older saves also mark ordinary speakers. Only an explicit reaction moves a sprite.
      const reaction = track.actor.focus && !track.exit ? phase : 0
      const travel = page.cue === 'enter' && track.enter ? side * (1 - opacity) * portraits.motion.enterCqw :
        page.cue === 'exit' && track.exit ? side * (1 - opacity) * portraits.motion.exitCqw : 0
      const lift = page.action === 'lift' && !modelLift && !liftPending ? -reaction * portraits.motion.liftCqh : 0
      el.style.translate = travel || lift ? travel + 'cqw ' + lift + 'cqh' : ''
      if (track.exit && progress === 1) {
        el.remove()
        release(img)
      }
    }
    if (progress === 1 && actors.some(({track}) => track.exit)) animation?.prune()
  }
}

// Scan only the nearby, already loaded pages, even on long histories.
function nearbyBackground(pages: readonly Page[], index: number, step: -1 | 1) {
  for (let distance = 1; distance <= lookahead; distance++) {
    const neighbor = pages[index + step * distance]
    if (!neighbor) break
    const { background } = neighbor
    if (background && background !== pages[index].background) return background
  }
}

// Only the first upcoming shot with new actors needs players. Do not ask
// for more history, move the read cursor or attach their canvases yet.
export function prepareIdle(animation: IdleStage | undefined, pages: readonly Page[], index: number) {
  if (!animation) return
  const onScreen = new Set(pages[index].actors.map(a => a.id))
  for (let i = index + 1; i <= index + lookahead && i < pages.length; i++) {
    const next = pages[i].actors.filter(a => !onScreen.has(a.id))
    if (next.length) {
      animation.prepare(next.map(a => a.id))
      return
    }
  }
  animation.prepare([])
}

export function prepareStage(art: HTMLElement, pages: readonly Page[], index: number, preload: StageImages, animation?: IdleStage) {
  const page = pages[index]
  const paint = renderStage(art, pages[index - 1] ?? page, page, preload, animation)
  prepareIdle(animation, pages, index)
  // The paired reader has its own pack queue. Mobile demand starts here,
  // when renderStage actually places a node on the stage.
  if (preload.pool) return paint
  const wanted = new Set<string>()
  for (const step of [1, -1] as const) {
    const background = nearbyBackground(pages, index, step)
    if (background && (!preload.lastPublic || background !== sourceOf(preload.lastPublic))) wanted.add(background)
  }
  for (const actor of pages[index + 1]?.actors ?? []) wanted.add(actor.src)
  for (const el of images(art)) wanted.delete(sourceOf(el))

  const { upcoming } = preload
  for (const src of upcoming.keys()) if (!wanted.has(src)) upcoming.delete(src)
  for (const src of wanted) if (!upcoming.has(src)) upcoming.set(src, image(src))
  return paint
}
