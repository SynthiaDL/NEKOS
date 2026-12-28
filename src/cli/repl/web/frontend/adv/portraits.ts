type Crop = { anchorY: number, crop: number }
type Portrait = {
  id: string
  name: string
  aliases: string[]
  pairLeftPositions?: number[]
  groupLayer: number
  pairFrame?: Crop
  nearFrame?: Crop
  pairMaxHeightCqw?: number
}
type Headroom = {
  minPx: number
  heightPct: number
  addPx: number
  balance?: { heightPct: number, widthPct: number }
}
export type PortraitCatalog = {
  expressions: {
    neutral: string
    labels: Record<string, string>
    overrides: Record<string, Record<string, string>>
    eyes: {
      labels: Record<string, string>
      actors: Record<string, string[]>
      overrides: Record<string, Record<string, string>>
    }
  }
  canvas: { width: number, height: number }
  motion: { enterCqw: number, exitCqw: number, liftCqh: number }
  pair: { chinY: number, clearancePx: number }
  headroom: Record<string, Headroom>
  lenses: Record<string, Crop & { maxHeightCqw: number, headroom: string }>
  layouts: { positions: number[], lens: string }[]
  actors: Portrait[]
}

function topSpace(h: Headroom) {
  const terms = [h.minPx + 'px', h.heightPct + 'cqh + ' + h.addPx + 'px']
  if (h.balance) terms.push(h.balance.heightPct + 'cqh - ' + h.balance.widthPct + 'cqw')
  return 'max(' + terms.join(', ') + ')'
}

// The host validates the catalog. Story pages can only select known IDs and
// cameras. Resolve the entire shot once so everyone keeps a common baseline.
export function portraitPack(pack: PortraitCatalog) {
  const actors = new Map(pack.actors.map(a => [a.id, a]))
  // Match the director's exact names and aliases across the whole cast.
  // IDs identify actors in a shot, but are not additional speaker names.
  function speakerId(label: string) {
    let match: string | undefined
    for (const actor of pack.actors) {
      if (actor.name !== label && !actor.aliases.includes(label)) continue
      if (match !== undefined) return
      match = actor.id
    }
    return match
  }
  function shot(camera: string | undefined, cast: readonly { id: string }[], basis=cast.length) {
    if (!camera || camera === 'empty') return
    const pair = basis === 2 && camera !== 'near'
    const lens = pack.lenses[camera === 'near' ? 'near' : pack.layouts[basis - 1].lens]
    const close = camera === 'near' ? actors.get(cast[0].id)!.nearFrame : undefined
    let { anchorY, crop } = close ?? lens
    let { maxHeightCqw } = lens
    if (pair) {
      for (const { id } of cast) {
        const { pairFrame, pairMaxHeightCqw } = actors.get(id)!
        if (pairFrame && (pairFrame.anchorY < anchorY ||
            (pairFrame.anchorY === anchorY && pairFrame.crop > crop))) {
          anchorY = pairFrame.anchorY
          crop = pairFrame.crop
        }
        if (pairMaxHeightCqw !== undefined) maxHeightCqw = Math.min(maxHeightCqw, pairMaxHeightCqw)
      }
    }
    return {
      pair,
      headroom: topSpace(pack.headroom[lens.headroom]),
      maxHeightCqw, anchorY, crop
    }
  }
  function actorHasEye(actorId: string, eyeId: string) {
    return Object.hasOwn(pack.expressions.eyes.actors, actorId) &&
      pack.expressions.eyes.actors[actorId].includes(eyeId)
  }
  return { actors, speakerId, actorHasEye, shot, canvas: pack.canvas, pair: pack.pair, motion: pack.motion,
    capacity: pack.layouts.length, expressions: pack.expressions }
}

// One immutable catalog per loaded client. The service worker never caches pack data.
export let portraits: ReturnType<typeof portraitPack>

export function maxAnchorY(pack: PortraitCatalog): number {
  let max = 0
  for (const lens of Object.values(pack.lenses)) max = Math.max(max, lens.anchorY)
  for (const actor of pack.actors) {
    if (actor.pairFrame) max = Math.max(max, actor.pairFrame.anchorY)
    if (actor.nearFrame) max = Math.max(max, actor.nearFrame.anchorY)
  }
  return max
}

export let idleBottom: number | undefined
export function installPortraits(catalog: PortraitCatalog, bottom?: unknown) {
  const pack = portraitPack(catalog)
  let nextBottom: number | undefined
  if (bottom !== undefined && bottom !== null) {
    if (typeof bottom !== 'number' || !Number.isInteger(bottom) ||
        bottom <= maxAnchorY(catalog) || bottom > catalog.canvas.height ||
        bottom * 100 <= catalog.canvas.height * 7) {
      throw new TypeError('待机下界无效')
    }
    nextBottom = bottom
  }
  portraits = pack
  idleBottom = nextBottom
}

export async function loadContent() {
  const response = await fetch('/content.json', { cache:'no-store', mode:'same-origin' })
  if (!response.ok) throw Error('无法读取作品信息')
  const { portraits: layout, notice, idleBottom: bottom } = await response.json()
  if (typeof notice !== 'string' || !notice.trim()) throw Error('缺少作品说明')
  installPortraits(layout, bottom)
  // The standalone preview has no paired state endpoint.
  return {notice, host:response.headers.get('X-NEKOS-Host')}
}
