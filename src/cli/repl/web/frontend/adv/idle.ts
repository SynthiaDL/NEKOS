import { createDevice, type Device, type IdleFrame, type IdleTimelines, type Player } from './emote.ts'
import { isTimelineName } from './idle-format.ts'
import { portraits } from './portraits.ts'

export type { IdleFrame, IdleTimelines }
export type DeviceFactory = (url: string, source: {width: number, height: number}, signal: AbortSignal) => Promise<Device>

type Model = {
  canvas: HTMLCanvasElement
  player?: Player
}
type Appearance = {
  layer: HTMLElement
  image: HTMLImageElement
  model: Model
  exiting: boolean
}

function plainObject(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new TypeError('待机定位无效')
  return value as Record<string, unknown>
}

export function readFrame(header: string | null): IdleFrame {
  if (!header) throw new TypeError('待机定位无效')
  let parsed: unknown
  try { parsed = JSON.parse(header) } catch { throw new TypeError('待机定位无效') }
  const frame = plainObject(parsed)
  const { eyeX, eyeY, scale, timelines } = frame
  if (typeof eyeX !== 'number' || !Number.isFinite(eyeX) || eyeX <= 0 || eyeX > portraits.canvas.width ||
      typeof eyeY !== 'number' || !Number.isFinite(eyeY) || eyeY <= 0 || eyeY > portraits.canvas.height ||
      typeof scale !== 'number' || !Number.isFinite(scale) || scale < 0.01 || scale > 20) {
    throw new TypeError('待机定位无效')
  }
  const names = plainObject(timelines)
  if (!Object.hasOwn(names, 'main') || !Object.hasOwn(names, 'waiting')) throw new TypeError('待机定位无效')
  const { main, waiting } = names
  if (!isTimelineName(main) || !isTimelineName(waiting)) throw new TypeError('待机定位无效')
  return { eyeX, eyeY, scale, timelines: { main, waiting } }
}

export type IdleSession = ReturnType<typeof createIdleSession>
export type IdleStage = ReturnType<IdleSession['attach']>

// One device and one player per authorized actor for the selected save.
// Only a mounted stage owns DOM layers and a frame clock.
export function createIdleSession(bottom: number, reduced: () => boolean, openDevice: DeviceFactory = createDevice) {
  const models = new Map<string, Model>()
  const queued = new Set<string>()
  const loadingActors = new Set<string>()
  const lifetime = new AbortController()
  const {signal} = lifetime
  let loading: Promise<Device | undefined> | undefined
  let device: Device | undefined
  let stage: {wake(): void, destroy(): void} | undefined

  function finish(model: Model) {
    const player = model.player
    model.player = undefined
    model.canvas.hidden = true
    try { player?.finish() } catch { /* device lost */ }
  }

  function destroy() {
    stage?.destroy()
    queued.clear()
    for (const model of models.values()) finish(model)
    models.clear()
    try { device?.destroy() } catch { /* device lost */ }
    device = undefined
    loading = undefined
    lifetime.abort()
  }

  async function load(id: string, model: Model) {
    const url = '/api/adv/idle/v1/' + id
    try {
      const download = AbortSignal.any([signal, AbortSignal.timeout(60_000)])
      const response = await fetch(url + '.psb', {mode: 'same-origin', cache: 'no-store', signal: download})
      if (response.status !== 200) {
        await response.body?.cancel()
        return
      }
      const data = new Uint8Array(await response.arrayBuffer())
      const frame = readFrame(response.headers.get('x-nekos-idle-frame'))
      if (signal.aborted || reduced() || data.length < 40 || data[0] !== 80 || data[1] !== 83 ||
          data[2] !== 66 || data[3] !== 0) return
      if (!loading) {
        const attempt = openDevice(url + '.js', portraits.canvas, signal).then(
          ready => {
            if (signal.aborted) {
              try { ready.destroy() } catch { /* already lost */ }
              return undefined
            }
            device = ready
            return ready
          },
          error => {
            if (loading === attempt) loading = undefined
            throw error
          }
        )
        loading = attempt
      }
      const ready = await loading
      if (!ready || signal.aborted || reduced()) return
      model.player = ready.open(data, frame, model.canvas)
      if (signal.aborted) {
        finish(model)
        return
      }
      stage?.wake()
    } catch {
      finish(model)
    } finally {
      loadingActors.delete(id)
      pump()
    }
  }

  // Leave HTTP/1.1 connections for SSE, cancellation and the static fallback.
  // Only a subsequent preload can retry a failed download.
  function pump() {
    if (signal.aborted || reduced()) return
    for (const id of queued) {
      if (loadingActors.size >= 2) break
      queued.delete(id)
      loadingActors.add(id)
      void load(id, models.get(id)!)
    }
  }

  function preload(ids: Iterable<string>) {
    if (signal.aborted) return
    for (const id of ids) {
      if (!portraits.actors.has(id) || models.get(id)?.player || loadingActors.has(id)) continue
      // Keep one stable layer even when motion starts disabled or a load fails.
      if (!models.has(id)) {
        const canvas = document.createElement('canvas')
        canvas.hidden = true
        const edge = bottom / portraits.canvas.height * 100
        canvas.style.maskImage = 'linear-gradient(black ' + (edge - 7) + '%, transparent ' + edge + '%)'
        models.set(id, {canvas})
      }
      queued.add(id)
    }
    pump()
  }

  function attach(art: HTMLElement, paused: () => boolean = () => false) {
    stage?.destroy()
    art.style.setProperty('--idle-bottom', String(bottom))
    const visible = new Map<string, Appearance>()
    let raf = 0, last = 0

    function hideReduced() {
      for (const {model, image} of visible.values()) {
        model.canvas.hidden = true
        image.style.visibility = ''
      }
      last = 0
    }

    function detach() {
      if (stage !== mounted) return
      cancelAnimationFrame(raf)
      raf = 0
      for (const {model, image} of visible.values()) {
        model.canvas.remove()
        image.style.visibility = ''
      }
      visible.clear()
      art.style.removeProperty('--idle-bottom')
      stage = undefined
    }

    function wake() {
      if (reduced()) {
        cancelAnimationFrame(raf)
        raf = 0
        hideReduced()
        return
      }
      if (!device || !visible.size || paused() || document.hidden || !art.offsetWidth) {
        cancelAnimationFrame(raf)
        raf = 0
        last = 0
        return
      }
      if (!raf) raf = requestAnimationFrame(draw)
    }

    function draw(now: number) {
      raf = 0
      if (!device || !visible.size) return
      if (reduced()) {
        hideReduced()
        return
      }
      if (paused() || document.hidden || !art.offsetWidth) {
        last = 0
        return
      }
      const active = [...visible.values()].filter(({model, exiting}) =>
        model.player && !(exiting && model.canvas.hidden))
      if (!active.length) {
        last = 0
        return
      }
      wake()
      if (last && now - last < 1000 / 30 - 1) return
      const elapsed = last ? Math.min(now - last, 100) : 0
      last = now
      const width = Math.max(...active.map(s => s.layer.offsetWidth))
      const pixels = Math.ceil(width * (globalThis.devicePixelRatio || 1) / 64) * 64
      try {
        device.resize(Math.max(256, Math.min(1536, pixels)))
      } catch {
        destroy()
        return
      }
      for (const {model, image} of active) {
        try {
          model.player!.draw(elapsed)
          if (model.canvas.hidden) {
            model.canvas.hidden = false
            image.style.visibility = 'hidden'
          }
        } catch {
          finish(model)
          image.style.visibility = ''
        }
      }
    }

    function actor(id: string, image: HTMLImageElement, exiting: boolean): HTMLElement {
      const model = models.get(id)
      if (!model ||
          image.src !== new URL('/api/adv/actors/v1/' + id + '.png', document.baseURI).href) return image
      const old = visible.get(id)
      image.className = ''
      if (old && old.image === image) {
        old.exiting = exiting
        return old.layer
      }
      const layer = document.createElement('div')
      layer.className = 'adv-actor'
      layer.style.aspectRatio = portraits.canvas.width + '/' + portraits.canvas.height
      // A decoded image may previously have been the positioned actor itself.
      image.style.cssText = ''
      if (reduced()) model.canvas.hidden = true
      image.style.visibility = model.canvas.hidden ? '' : 'hidden'
      layer.append(image, model.canvas)
      visible.set(id, {layer, image, model, exiting})
      return layer
    }

    function prune() {
      for (const [id, {layer, model, image}] of visible) {
        if (layer.parentElement === art) continue
        model.canvas.remove()
        image.style.visibility = ''
        visible.delete(id)
      }
    }

    function sync() {
      prune()
      // A page change can reuse the last frame without interrupting the
      // idle clock. Only draw synchronously to reveal a ready actor.
      const needsFirstFrame = [...visible.values()].some(({model, exiting}) =>
        !exiting && model.player && model.canvas.hidden)
      if (!needsFirstFrame) {
        wake()
        return
      }
      cancelAnimationFrame(raf)
      raf = 0
      last = 0
      draw(performance.now())
    }

    const mounted = {actor, sync, prune, wake, destroy: detach}
    stage = mounted
    return mounted
  }
  return {preload, attach, destroy}
}
