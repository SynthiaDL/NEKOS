import { bodyPoseAxes, createDevice, prepareDriver, type Device, type IdleFrame, type IdleTimelines, type Player, type BodyPose } from './emote.ts'
import { isCurveLift, isLift, isSpecialEyeSlot, isTimelineName, MAX_FRAME_HEADER_BYTES } from './idle-format.ts'
import { portraits } from './portraits.ts'
import { portraitUrl } from './direction.ts'
import { sourceOf } from './images.ts'

export type { IdleFrame, IdleTimelines }
export type DeviceFactory = (url: string, source: {width: number, height: number}, signal: AbortSignal) => Promise<Device>

const drawIntervalMs = 1000 / 60

type Model = {
  canvas: HTMLCanvasElement
  player?: Player
  archive?: {blob: Blob, frame: IdleFrame}
}
type Appearance = {
  layer: HTMLElement
  image: HTMLImageElement
  model: Model
  exiting: boolean
  pose?: BodyPose
  poseDirty?: boolean
  target: string | null
  eye: string | null
  restore: boolean
}

function sameBodyPose(a: BodyPose | undefined, b: BodyPose | undefined) {
  return bodyPoseAxes.every(axis => (a?.[axis] ?? 0) === (b?.[axis] ?? 0))
}

function plainObject(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new TypeError('待机定位无效')
  return value as Record<string, unknown>
}

const utf8 = new TextEncoder()

export function readFrame(header: string | null, actorId: string): IdleFrame {
  if (!portraits.actors.has(actorId) || !header || header.length > MAX_FRAME_HEADER_BYTES ||
      utf8.encode(header).length > MAX_FRAME_HEADER_BYTES) {
    throw new TypeError('待机定位无效')
  }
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
  if (Object.keys(names).length !== 3 || !Object.hasOwn(names, 'main') || !Object.hasOwn(names, 'waiting')) {
    throw new TypeError('待机定位无效')
  }
  const { main, waiting, lift } = names
  if (!isTimelineName(main) || !isTimelineName(waiting)) throw new TypeError('待机定位无效')
  if (!Object.hasOwn(names, 'lift') || !isLift(lift) || (!isCurveLift(lift) && lift.timeline === waiting)) throw new TypeError('微跳映射无效')
  const tracks = plainObject(frame.expressions)
  const {labels, neutral, eyes: eyeCatalog} = portraits.expressions
  const ids = Object.keys(labels)
  if (Object.keys(tracks).length !== ids.length || !Object.hasOwn(tracks, neutral) || tracks[neutral] !== main) throw new TypeError('表情映射无效')
  const used = new Set([waiting])
  if (!isCurveLift(lift)) used.add(lift.timeline)
  const expressions = Object.fromEntries(ids.map(id => {
    if (!Object.hasOwn(tracks, id)) throw new TypeError('表情映射无效')
    const name = tracks[id]
    if (!isTimelineName(name) || used.has(name)) throw new TypeError('表情映射无效')
    used.add(name)
    return [id, name] as const
  }))
  const rawEyes = plainObject(frame.eyes)
  const expectedEyes = Object.hasOwn(eyeCatalog.actors, actorId) ? eyeCatalog.actors[actorId] : []
  if (Object.keys(rawEyes).length !== expectedEyes.length) throw new TypeError('特殊眼型映射无效')
  const usedSlots = new Set<number>()
  const eyes = Object.fromEntries(expectedEyes.map(id => {
    if (!Object.hasOwn(rawEyes, id)) throw new TypeError('特殊眼型映射无效')
    const slot = rawEyes[id]
    if (!isSpecialEyeSlot(slot) || usedSlots.has(slot)) throw new TypeError('特殊眼型映射无效')
    usedSlots.add(slot)
    return [id, slot] as const
  }))
  return { eyeX, eyeY, scale, timelines: { main, waiting, lift }, expressions, eyes }
}

export type IdleSession = ReturnType<typeof createIdleSession>
export type IdleStage = ReturnType<IdleSession['attach']>

// A pairing owns one device and the installed models across saves.
// Only a mounted stage owns DOM layers and a frame clock.
export function createIdleSession(bottom: number, reduced: () => boolean, openDevice?: DeviceFactory, mobile = false) {
  const models = new Map<string, Model>()
  const queued = new Set<string>()
  const loadingActors = new Set<string>()
  const wanted = new Set<string>()
  const upcoming = new Set<string>()
  const needed = (id: string) => wanted.has(id) || upcoming.has(id)
  const lifetime = new AbortController()
  const {signal} = lifetime
  let driver: Promise<Awaited<ReturnType<typeof prepareDriver>> | undefined> | undefined
  let loading: Promise<Device | undefined> | undefined
  let device: Device | undefined
  let stage: {wake(): void, destroy(): void} | undefined
  let pumpScheduled = false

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
    driver = undefined
    lifetime.abort()
  }

  async function open(url: string) {
    if (openDevice) return openDevice(url, portraits.canvas, signal)
    const prepared = await driver
    driver = undefined
    return createDevice(url, portraits.canvas, signal, prepared)
  }

  function ensureDevice(url: string) {
    if (loading) return loading
    const attempt = open(url).then(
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
    return attempt
  }

  async function load(id: string, model: Model) {
    const url = '/api/adv/idle/v1/' + id
    try {
      let frame: IdleFrame | undefined
      let data: Uint8Array | undefined
      if (!model.archive) {
        const download = AbortSignal.any([signal, AbortSignal.timeout(60_000)])
        const response = await fetch(url + (mobile ? '.psb.gz' : '.psb'),
          {mode: 'same-origin', cache: 'no-store', signal: download})
        if (response.status !== 200) {
          await response.body?.cancel()
          return
        }
        frame = readFrame(response.headers.get('x-nekos-idle-frame'), id)
        if (mobile) {
          model.archive = {blob: await response.blob(), frame}
          if (!openDevice && !loading && !signal.aborted && !reduced()) {
            driver ??= prepareDriver(url + '.js', signal).catch(() => undefined)
          }
        } else data = new Uint8Array(await response.arrayBuffer())
      }
      if (model.archive) {
        if (!needed(id) || reduced() || signal.aborted) return
        frame = model.archive.frame
        try {
          const stream = model.archive.blob.stream().pipeThrough(new DecompressionStream('gzip'))
          data = new Uint8Array(await new Response(stream).arrayBuffer())
        } catch {
          model.archive = undefined
          return
        }
      }
      if (signal.aborted || reduced() || (mobile && !needed(id)) || !data || !frame) return
      if (data.length < 40 || data[0] !== 80 || data[1] !== 83 || data[2] !== 66 || data[3] !== 0) {
        model.archive = undefined
        return
      }
      const ready = await ensureDevice(url + '.js')
      if (!ready || signal.aborted || reduced() || (mobile && !needed(id))) return
      model.player = ready.open(data, frame, model.canvas)
      model.archive = undefined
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

  // Bound simultaneous model transfers and inflation even on HTTP/2.
  // Retry failed downloads on a subsequent preload or mobile appearance.
  function pump() {
    if (signal.aborted || reduced()) return
    while (queued.size && loadingActors.size < 2) {
      const id = [...wanted, ...upcoming].find(id => queued.has(id)) ?? queued.values().next().value!
      queued.delete(id)
      loadingActors.add(id)
      void load(id, models.get(id)!)
    }
  }

  // Mount and page renders populate wanted and upcoming in the same call stack.
  // Coalesce mobile pumps into one microtask so visible/upcoming actors fill both slots first.
  function schedulePump() {
    if (!mobile) {
      pump()
      return
    }
    if (pumpScheduled) return
    pumpScheduled = true
    queueMicrotask(() => {
      pumpScheduled = false
      pump()
    })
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
      if (!models.get(id)?.archive || needed(id)) queued.add(id)
    }
    schedulePump()
  }

  function attach(art: HTMLElement, paused: () => boolean = () => false) {
    stage?.destroy()
    art.style.setProperty('--idle-bottom', String(bottom))
    const visible = new Map<string, Appearance>()
    let raf = 0, nextDraw = 0
    let last: number | undefined
    let speaker: Appearance | undefined
    let jumping: Appearance | undefined
    let aperture = 0

    function stopLift() {
      if (!jumping) return
      const {model, image} = jumping
      jumping = undefined
      try { model.player?.stopLift() } catch {
        finish(model)
        image.style.visibility = ''
      }
    }

    function startLift(id: string) {
      const actor = visible.get(id)
      if (stage !== mounted || !actor || actor.restore || !canPresent(id)) return false
      if (jumping) stopLift()
      try {
        if (!actor.model.player?.startLift()) return false
        jumping = actor
        return true
      } catch {
        finish(actor.model)
        actor.image.style.visibility = ''
        return false
      }
    }

    function lifting() {
      return !!jumping?.model.player?.lifting
    }

    function silence() {
      if (!speaker) return
      const {model, image} = speaker
      speaker = undefined
      try {
        model.player?.silence()
      } catch {
        finish(model)
        image.style.visibility = ''
      }
    }

    // Keep the latest sample on this mount, never on a pending download.
    // Only an already displayed, capable player can hold auto advance.
    function mouth(id: string, value: number): boolean {
      const actor = visible.get(id)
      if (!actor || actor.exiting || reduced()) return false
      if (actor !== speaker) silence()
      speaker = actor
      aperture = value
      return !actor.model.canvas.hidden && !!actor.model.player?.canTalk
    }

    function hideReduced() {
      stopLift()
      silence()
      for (const actor of visible.values()) {
        actor.model.canvas.hidden = true
        actor.image.style.visibility = ''
        actor.restore = true
      }
      last = undefined
    }

    function detach() {
      if (stage !== mounted) return
      stopLift()
      silence()
      cancelAnimationFrame(raf)
      raf = 0
      for (const {model, image} of visible.values()) {
        model.canvas.remove()
        image.style.visibility = ''
      }
      wanted.clear()
      upcoming.clear()
      visible.clear()
      art.style.removeProperty('--idle-bottom')
      stage = undefined
    }

    function wake() {
      if (stage !== mounted) return
      if (reduced()) {
        cancelAnimationFrame(raf)
        raf = 0
        hideReduced()
        return
      }
      if (!device || !visible.size || paused() || document.hidden || !art.offsetWidth) {
        cancelAnimationFrame(raf)
        raf = 0
        last = undefined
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
        last = undefined
        return
      }
      // An exit moves the last rendered canvas, updating only when its pose
      // changes. A late model must never replace the PNG halfway through exit.
      const active = [...visible.values()].filter(({model, exiting, poseDirty}) =>
        model.player && (!exiting || (!model.canvas.hidden && poseDirty)))
      if (!active.length) {
        last = undefined
        return
      }
      const live = active.some(({exiting}) => !exiting)
      if (live) {
        wake()
        // Keep the 60 Hz schedule across uneven rAF intervals (e.g. 144 Hz).
        // Drop missed frames after a stall, but advance the model by real time.
        if (last === undefined || now >= nextDraw + drawIntervalMs) nextDraw = now
        if (now < nextDraw - 1) return
        nextDraw += drawIntervalMs
      }
      const elapsed = !live || last === undefined ? 0 : Math.min(now - last, 100)
      if (live) last = now
      else last = undefined
      const width = Math.max(...active.map(s => s.layer.offsetWidth))
      const pixels = Math.ceil(width * (globalThis.devicePixelRatio || 1) / 64) * 64
      try {
        device.resize(Math.max(256, Math.min(1536, pixels)))
      } catch {
        destroy()
        return
      }
      for (const actor of active) {
        const {model, image, exiting} = actor
        try {
          model.player!.draw(
            exiting ? 0 : elapsed,
            actor.target,
            actor.eye,
            exiting ? false : actor.restore,
            !exiting && actor === speaker ? aperture : 0,
            actor.pose
          )
          if (!exiting) actor.restore = false
          actor.poseDirty = false
          if (!exiting && model.canvas.hidden) {
            model.canvas.hidden = false
            image.style.visibility = 'hidden'
          }
        } catch {
          finish(model)
          image.style.visibility = ''
        }
      }
    }

    function prepare(ids: readonly string[]) {
      if (!mobile || signal.aborted || stage !== mounted) return
      upcoming.clear()
      for (const id of ids) {
        const model = models.get(id)
        if (!model || model.player) continue
        upcoming.add(id)
        if (!loadingActors.has(id)) queued.add(id)
      }
      // Overlap the shared device setup with transfer and inflation. Only
      // actor() may put the prepared player on stage or advance its clock.
      const first = upcoming.values().next().value
      if (first && !reduced()) {
        void ensureDevice('/api/adv/idle/v1/' + first + '.js').catch(() => {})
      }
      schedulePump()
    }

    function actor(id: string, image: HTMLImageElement, exiting: boolean): HTMLElement {
      const model = models.get(id)
      if (stage !== mounted || !model ||
          sourceOf(image) !== new URL(portraitUrl(id), document.baseURI).href) return image
      if (!exiting) {
        wanted.add(id)
        if (mobile && !model.player) {
          if (!reduced()) void ensureDevice('/api/adv/idle/v1/' + id + '.js').catch(() => {})
          if (!loadingActors.has(id)) {
            queued.add(id)
            schedulePump()
          }
        }
      }
      const old = visible.get(id)
      if (old && old === speaker && (exiting || old.image !== image)) silence()
      image.className = ''
      if (old && old.image === image) {
        if (old.exiting && !exiting) old.restore = true
        old.exiting = exiting
        return old.layer
      }
      const layer = document.createElement('div')
      layer.className = 'adv-actor'
      layer.style.aspectRatio = portraits.canvas.width + '/' + portraits.canvas.height
      // A decoded image may previously have been the positioned actor itself.
      image.style.cssText = ''
      if (!old || reduced()) model.canvas.hidden = true
      image.style.visibility = model.canvas.hidden ? '' : 'hidden'
      layer.append(image, model.canvas)
      visible.set(id, {layer, image, model, exiting, pose: old?.pose, target: old?.target ?? null,
        eye: old?.eye ?? null, restore: !old || old.restore || old.exiting})
      return layer
    }

    // Targets belong to this mount, never to a download or a cached model.
    // Late loads and resumed stages draw the latest requested pose directly.
    function expression(id: string, target: string | null, eye: string | null, restore: boolean) {
      const actor = visible.get(id)
      if (!actor || actor.exiting) return
      actor.target = target
      actor.eye = eye
      actor.restore ||= restore || !actor.model.player || reduced()
    }

    function canPresent(id: string) {
      const actor = visible.get(id)
      return !!actor && !actor.exiting && !reduced() && !!actor.model.player && !actor.model.canvas.hidden
    }

    function prune() {
      for (const [id, actor] of visible) {
        const {layer, model, image} = actor
        if (layer.parentElement === art) continue
        if (actor === jumping) stopLift()
        if (actor === speaker) silence()
        model.canvas.remove()
        image.style.visibility = ''
        wanted.delete(id)
        visible.delete(id)
      }
    }

    function sync() {
      if (stage !== mounted) return
      prune()
      // Preserve the idle clock across ordinary pages. Draw synchronously
      // only to reveal a ready actor, apply a pose change, or restore a reading position.
      const needsFirstFrame = [...visible.values()].some(({model, exiting, restore, poseDirty}) =>
        model.player && (exiting ? !model.canvas.hidden && poseDirty : model.canvas.hidden || restore || poseDirty))
      if (!needsFirstFrame) {
        wake()
        return
      }
      cancelAnimationFrame(raf)
      raf = 0
      last = undefined
      draw(performance.now())
    }

    function pose(id: string, next: BodyPose | undefined) {
      const a = visible.get(id)
      if (!a || sameBodyPose(a.pose, next)) return
      a.pose = next ? { ...next } : undefined
      a.poseDirty = true
      if (a.exiting && !a.model.canvas.hidden) wake()
    }

    const mounted = {pose,actor, expression, canPresent, mouth, silence, startLift, stopLift, lifting,
      prepare, sync, prune, wake, destroy: detach}
    stage = mounted
    return mounted
  }
  return {preload, attach, destroy}
}
