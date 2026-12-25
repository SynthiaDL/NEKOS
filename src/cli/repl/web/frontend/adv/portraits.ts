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
  canvas: { width: number, height: number }
  motion: { enterCqw: number, exitCqw: number, liftCqh: number }
  pair: { chinY: number, clearancePx: number }
  headroom: Record<string, Headroom>
  lenses: Record<string, Crop & { maxHeightCqw: number, headroom: string, glanceCqw: number }>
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
  function shot(camera: string | undefined, cast: readonly { id: string }[]) {
    if (!camera || camera === 'empty') return
    const pair = camera === 'normal' && cast.length === 2
    const lens = pack.lenses[camera === 'near' ? 'near' : pack.layouts[cast.length - 1].lens]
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
      pair, glance: lens.glanceCqw,
      headroom: topSpace(pack.headroom[lens.headroom]),
      maxHeightCqw, anchorY, crop
    }
  }
  return { actors, shot, canvas: pack.canvas, pair: pack.pair, motion: pack.motion, capacity: pack.layouts.length }
}

// One immutable catalog per loaded client. The service worker never caches pack data.
export let portraits: ReturnType<typeof portraitPack>

export function installPortraits(catalog: PortraitCatalog) {
  portraits = portraitPack(catalog)
}

export async function loadContent() {
  const response = await fetch('/content.json', { cache:'no-store', mode:'same-origin' })
  if (!response.ok) throw Error('无法读取作品信息')
  const { portraits: layout, notice } = await response.json()
  if (typeof notice !== 'string' || !notice.trim()) throw Error('缺少作品说明')
  installPortraits(layout)
  // The standalone preview has no paired state endpoint.
  return {notice, host:response.headers.get('X-NEKOS-Host')}
}
