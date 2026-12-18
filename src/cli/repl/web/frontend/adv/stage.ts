import { actorTracks, frameAt, type Page } from './story.ts'

type Preload = Map<string, HTMLImageElement>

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
  el.onload = () => settle(true)
  el.onerror = () => settle(false)
  el.src = src
  return el
}

export function renderStage(art: HTMLElement, previous: Page, page: Page, preload: Preload) {
  // Keep a decoded node when two adjacent pages use the same asset, even
  // when the HTTP server sends Cache-Control: no-store.
  const old = Array.from(art.children) as HTMLImageElement[]
  const current = new Map(old.filter(el => !el.dataset.failed).map(el => [el.src, el]))
  function take(src: string, cls: string) {
    const pending = preload.get(src)
    const el = current.get(src) ?? (pending?.dataset.failed ? undefined : pending) ?? image(src)
    current.delete(src)
    preload.delete(src)
    el.className = cls
    el.style.opacity = '1'
    return el
  }
  const layer = document.createDocumentFragment()
  const changed = previous.background !== page.background
  const bg = page.background ? take(page.background, 'adv-bg') : null
  // Never carry a private location across a scene change, even during a slow load.
  const displayed = old.reverse().find(el => el.classList.contains('adv-bg') && !el.hidden)
  const from = !bg?.dataset.private && displayed && !displayed.dataset.private && displayed.src !== bg?.src && (bg || page.motion === 'fade')
    ? take(displayed.src, 'adv-bg adv-out') : null
  if (from) layer.append(from)
  if (bg) layer.append(bg)
  const actors = actorTracks(previous, page).map(track => {
    const el = take(track.actor.src, 'adv-actor')
    el.dataset.actor = track.actor.id
    el.dataset.focus = String(track.actor.focus)
    layer.append(el)
    return { el, track }
  })
  art.replaceChildren(layer)
  return (progress: number) => {
    if (from) {
      if (progress >= 1 && (!bg || !bg.hidden || bg.dataset.failed === 'yes')) from.remove()
      else if (!bg) from.style.opacity = String(1 - progress)
    }
    if (changed && bg && page.motion === 'fade') bg.style.opacity = String(progress)
    for (const { el, track } of actors) {
      const { x, opacity } = frameAt(track, progress)
      el.style.left = x + '%'
      el.style.opacity = String(opacity)
      if (track.exit && progress === 1) el.remove()
    }
  }
}

export function prepareStage(art: HTMLElement, previous: Page, page: Page, future: Page | undefined, preload: Preload) {
  const paint = renderStage(art, previous, page, preload)
  preload.clear()
  if (future) {
    const current = new Set(Array.from(art.children, el => (el as HTMLImageElement).src))
    for (const src of [future.background, ...future.actors.map(a => a.src)]) {
      if (!src || current.has(src) || preload.has(src)) continue
      const img = image(src)
      preload.set(src, img)
      img.decode().catch(() => {})
    }
  }
  return paint
}
