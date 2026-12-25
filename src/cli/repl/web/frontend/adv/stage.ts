import { actorTracks, frameAt, type Page } from './story.ts'
import { portraits } from './portraits.ts'
import type { IdleStage } from './idle.ts'

export type StageImages = {
  upcoming: Map<string, HTMLImageElement>
  lastPublic?: HTMLImageElement
}

const backgroundRadius = 4

function image(src: string) {
  const el = new Image()
  el.alt = ''
  el.draggable = false
  el.hidden = true
  if (/^(?:https?:\/\/[^/]+)?\/api\/adv\//.test(src)) el.dataset.private = 'yes'
  // Only touch this particular node. Late arrivals cannot replace another page.
  function settle(loaded: boolean) {
    el.hidden = !loaded
    if (!loaded) el.dataset.failed = 'yes'
    const previous = el.previousElementSibling
    if (el.classList.contains('adv-bg') && previous?.classList.contains('adv-out') &&
        (!loaded || el.style.opacity === '1')) previous.remove()
  }
  el.src = src
  // A load event can precede decoding. Keep the outgoing background in
  // place until pixels are ready, including on a jump without a preload.
  el.decode().then(() => settle(true), () => settle(false))
  return el
}

function images(art: HTMLElement) {
  return Array.from(art.children, el => (el.firstElementChild ?? el) as HTMLImageElement)
}

export function renderStage(art: HTMLElement, previous: Page, page: Page, preload: StageImages, animation?: IdleStage) {
  // Keep a decoded node when two adjacent pages use the same asset, even
  // when the HTTP server sends Cache-Control: no-store.
  const old = images(art)
  const current = new Map(old.filter(el => !el.dataset.failed).map(el => [el.src, el]))
  function take(src: string, cls: string) {
    const pending = preload.lastPublic?.src === src ? preload.lastPublic : preload.upcoming.get(src)
    const el = current.get(src) ?? (pending?.dataset.failed ? undefined : pending) ?? image(src)
    current.delete(src)
    preload.upcoming.delete(src)
    if (el === preload.lastPublic) preload.lastPublic = undefined
    el.className = cls
    el.style.opacity = '1'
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
    ? take(outgoing.src, 'adv-bg adv-out') : null
  // Back and A → B → A can reuse this node after the transition removes it.
  if (outgoing) preload.lastPublic = outgoing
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
    return { el, track, pair: shot?.pair }
  })
  art.replaceChildren(layer)
  animation?.sync()
  return (progress: number) => {
    if (from) {
      if (progress >= 1 && (!bg || !bg.hidden || bg.dataset.failed === 'yes')) from.remove()
      else if (!bg) from.style.opacity = String(1 - progress)
    }
    if (changed && bg && page.motion === 'fade') bg.style.opacity = String(progress)
    const phase = progress === 0 || progress === 1 ? 0 : Math.sin(Math.PI * progress) ** 2
    for (const { el, track, pair } of actors) {
      const { x, opacity } = frameAt(track, progress)
      // Keep the pair inside the central 16:9 area on wide phones.
      el.style.left = pair ? 'calc(50% + ' + (x - 50) + ' * min(1cqw, 16cqh / 9))' : x + '%'
      el.style.opacity = String(opacity)
      const side = track.actor.x < 50 ? -1 : 1
      // Older saves also mark ordinary speakers. Only an explicit reaction moves a sprite.
      const reaction = track.actor.focus && !track.exit ? phase : 0
      const move = page.cue === 'enter' && track.enter ? side * (1 - opacity) * portraits.motion.enterCqw :
        page.cue === 'exit' && track.exit ? side * (1 - opacity) * portraits.motion.exitCqw :
          page.cue === 'look' && currentShot ? reaction * currentShot.glance : 0
      const lift = page.cue === 'lift' ? -reaction * portraits.motion.liftCqh : 0
      el.style.translate = move || lift ? move + 'cqw ' + lift + 'cqh' : ''
      if (track.exit && progress === 1) el.remove()
    }
    if (progress === 1 && actors.some(({track}) => track.exit)) animation?.prune()
  }
}

// Scan only the nearby, already loaded pages, even on long histories.
function nearbyBackground(pages: readonly Page[], index: number, step: -1 | 1) {
  for (let distance = 1; distance <= backgroundRadius; distance++) {
    const neighbor = pages[index + step * distance]
    if (!neighbor) break
    const { background } = neighbor
    if (background && background !== pages[index].background) return background
  }
}

export function prepareStage(art: HTMLElement, pages: readonly Page[], index: number, preload: StageImages, animation?: IdleStage) {
  const page = pages[index]
  const paint = renderStage(art, pages[index - 1] ?? page, page, preload, animation)
  const wanted = new Set<string>()
  for (const step of [1, -1] as const) {
    const background = nearbyBackground(pages, index, step)
    if (background && background !== preload.lastPublic?.src) wanted.add(background)
  }
  for (const actor of pages[index + 1]?.actors ?? []) wanted.add(actor.src)
  for (const el of images(art)) wanted.delete(el.src)

  const { upcoming } = preload
  for (const src of upcoming.keys()) if (!wanted.has(src)) upcoming.delete(src)
  for (const src of wanted) if (!upcoming.has(src)) upcoming.set(src, image(src))
  return paint
}
