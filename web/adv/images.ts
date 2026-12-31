import type { HistoryPage } from '../protocol/boundary.ts'
import { portraitUrl } from './direction.ts'
import { portraits } from './portraits.ts'

export const sourceOf = (el: HTMLImageElement) => el.dataset?.source ?? el.src
export const decoding = new WeakMap<HTMLImageElement, Promise<void>>()
const attempts = new WeakMap<HTMLImageElement, object>()
const objectUrls = new WeakMap<HTMLImageElement, string>()
const released = new WeakSet<HTMLImageElement>()

function revoke(el: HTMLImageElement) {
  const url = objectUrls.get(el)
  if (!url) return
  objectUrls.delete(el)
  URL.revokeObjectURL(url)
}

export function release(el: HTMLImageElement) {
  released.add(el)
  revoke(el)
}

// Hold the outgoing background until the pixels (not just the file) are ready.
// Keep mobile blob URLs valid while an element stays displayed or cached in
// lastPublic, and revoke them on failure, retry or stage release.
function load(el: HTMLImageElement, src: string, file?: Promise<Blob>) {
  const attempt = {}
  attempts.set(el, attempt)
  const current = () => attempts.get(el) === attempt
  released.delete(el)
  revoke(el)
  delete el.dataset.failed
  function settle(loaded: boolean) {
    if (!current()) return
    if (!loaded) revoke(el)
    el.hidden = !loaded
    if (loaded) delete el.dataset.failed
    else el.dataset.failed = 'yes'
    const previous = el.previousElementSibling
    // A failed decode during a fade to black must not cut the old shot
    // short. The stage owns that shot until the destination is fully due.
    if (el.classList.contains('adv-bg') && previous?.classList.contains('adv-out') &&
        el.style.opacity === '1') previous.remove()
  }
  function decode(url: string) {
    el.src = url
    return el.decode()
  }
  const result = file ? file.then(async blob => {
    if (!current() || released.has(el)) throw Error('图片已释放')
    const url = URL.createObjectURL(blob)
    objectUrls.set(el, url)
    try {
      await decode(url)
    } catch (error) {
      if (current()) revoke(el)
      throw error
    }
    if (current() && released.has(el)) revoke(el)
  }) : decode(src)
  decoding.set(el, result.then(() => settle(true), () => settle(false)))
}

export const isPrivateSource = (src: string) => /^(?:https?:\/\/[^/]+)?\/api\/adv\//.test(src)

export function imageNode(src: string) {
  const el = new Image()
  el.alt = ''
  el.draggable = false
  el.hidden = true
  el.dataset.source = src
  if (isPrivateSource(src)) el.dataset.private = 'yes'
  return el
}

export function image(src: string) {
  const el = imageNode(src)
  load(el, src)
  return el
}

export type ImagePool = ReturnType<typeof createImagePool>

// One reader owns the fixed pack. Generated images live only in the current
// branch. A foreground request can take over a queued or running download.
export function createImagePool(mobile: boolean, assets: HistoryPage['assets']) {
  const absolute = (path: string) => new URL(path, document.baseURI).href
  const fixed = new Set(assets.backgrounds.map(absolute))
  if (assets.portraits) for (const id of portraits.actors.keys()) fixed.add(absolute(portraitUrl(id)))
  const queue = new Set<string>()
  const decoded = new Map<string, HTMLImageElement>()
  const files = new Map<string, {controller: AbortController, body: Promise<Blob>}>()
  let branch: string | undefined
  let announced = new Set<string>()
  let active = 0, closed = false

  function discard(src: string) {
    queue.delete(src)
    files.get(src)?.controller.abort()
    files.delete(src)
    const el = decoded.get(src)
    if (el?.hidden) el.removeAttribute('src')
    decoded.delete(src)
  }

  function select(id: string | undefined) {
    if (branch === id) return
    branch = id
    announced.clear()
    for (const src of [...queue, ...files.keys(), ...decoded.keys()]) if (!fixed.has(src)) discard(src)
  }

  function file(src: string) {
    const found = files.get(src)
    if (found) return found.body
    const controller = new AbortController()
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(60_000)])
    const body = fetch(src, {signal, cache: 'no-store', mode:'same-origin'}).then(async response => {
      if (!response.ok || response.headers.get('content-type') !== 'image/png') {
        await response.body?.cancel()
        throw Error('图片不可用')
      }
      const blob = await response.blob()
      signal.throwIfAborted()
      return blob
    })
    files.set(src, {controller, body})
    void body.catch(() => {
      if (files.get(src)?.controller === controller) files.delete(src)
    })
    return body
  }

  function evictFailed(el: HTMLImageElement, src: string, body: Promise<Blob>) {
    const task = decoding.get(el)!
    void task.then(() => {
      if (decoding.get(el) === task && !released.has(el) && el.dataset.failed &&
          files.get(src)?.body === body) files.delete(src)
    })
  }

  function get(src: string) {
    const found = decoded.get(src)
    if (found && !found.dataset.failed) return found
    const el = imageNode(src)
    loadInto(el, src)
    return el
  }

  function pump() {
    while (!closed && active < 2 && queue.size) {
      const src = queue.values().next().value!
      queue.delete(src)
      active++
      const task = mobile ? file(src) : decoding.get(get(src))!
      const done = () => { active--; pump() }
      void task.then(done, done)
    }
  }

  function schedule(urls: Iterable<string>) {
    for (const src of urls) {
      if (!files.has(src) && (!decoded.has(src) || decoded.get(src)?.dataset.failed)) queue.add(src)
    }
    pump()
  }

  function ready(urls: Set<string>, displayed: Set<string>) {
    for (const src of announced) if (!urls.has(src)) discard(src)
    const fresh = [...urls].filter(src => !announced.has(src) && !displayed.has(src))
    announced = urls
    // New arrivals take priority over the remainder of the fixed pack.
    const pending = [...queue]
    queue.clear()
    schedule([...fresh, ...pending])
  }

  function loadInto(el: HTMLImageElement, src: string) {
    if (closed) return
    queue.delete(src)
    if (mobile) {
      const body = file(src)
      load(el, src, body)
      evictFailed(el, src, body)
      return
    }
    decoded.set(src, el)
    load(el, src)
  }

  function destroy() {
    closed = true
    queue.clear()
    for (const src of [...files.keys(), ...decoded.keys()]) discard(src)
    announced.clear()
  }
  return {mobile, get, loadInto, select, ready, destroy, preload: () => schedule(fixed)}
}
