// Build boundary shared by Cargo, the Web client and standalone previews.
// Keep the schema compiler out of the browser bundle.
import { Ajv, type AnySchema } from 'ajv'
import type { PortraitCatalog } from '../src/cli/repl/web/frontend/adv/portraits.ts'

function object(properties: Record<string, AnySchema>, required = Object.keys(properties)) {
  return { type: 'object', properties, required, additionalProperties: false }
}
const number = { type: 'number', minimum: 0 }
const positive = { type: 'number', exclusiveMinimum: 0 }
const integer = { type: 'integer', minimum: 0 }
const dimension = { type: 'integer', minimum: 3 }
const label = { type: 'string', pattern: '^\\S(?:.*\\S)?$' }
const positions = { type: 'array', items: { ...integer, maximum: 100 } }
const crop = { anchorY: integer, crop: { type: 'integer', minimum: 1 } }
const headroom = object({
  minPx: number, heightPct: number, addPx: number,
  balance: object({ heightPct: positive, widthPct: positive })
}, ['minPx', 'heightPct', 'addPx'])
const lens = object({ ...crop, maxHeightCqw: positive, headroom: label, glanceCqw: positive })
const actor = object({
  id: { type: 'string', pattern: '^[a-z]+$' }, name: label,
  aliases: { type: 'array', items: label }, groupLayer: integer,
  pairFrame: object(crop), nearFrame: object(crop), pairLeftPositions: positions, pairMaxHeightCqw: positive
}, ['id', 'name', 'aliases', 'groupLayer'])
const ajv = new Ajv({ strict: true })
const valid = ajv.compile<PortraitCatalog>(object({
  canvas: object({ width: dimension, height: dimension }),
  motion: object({ enterCqw: positive, exitCqw: positive, liftCqh: positive }),
  pair: object({ chinY: integer, clearancePx: positive }),
  headroom: { type: 'object', additionalProperties: headroom },
  lenses: { type: 'object', additionalProperties: lens },
  layouts: { type: 'array', minItems: 2, items: object({ positions, lens: label }) },
  actors: { type: 'array', items: actor }
}))

export function checkPortraitCatalog(input: unknown) {
  if (!valid(input)) throw new TypeError('立绘清单 ' + ajv.errorsText(valid.errors))
  const { canvas, pair, headroom, lenses, layouts, actors } = input
  function require(ok: boolean, field: string) {
    if (!ok) throw new TypeError('立绘清单 ' + field)
  }
  // Match the decoded image budget at the PNG boundary.
  require(canvas.width * canvas.height * 4 <= 64 * 1024 * 1024, 'canvas')
  require(layouts.length <= actors.length, 'layouts')
  const checkPositions = (xs: number[], count: number, field: string) => require(
    xs.length === count && xs.every((x,i) => i === 0 || x > xs[i-1]), field)
  const used = new Set(['near'])
  layouts.forEach(({ positions, lens }, i) => {
    checkPositions(positions, i+1, 'layouts[' + i + '].positions')
    require(lens !== 'near' && Object.hasOwn(lenses, lens), 'layouts[' + i + '].lens')
    used.add(lens)
  })
  require(Object.hasOwn(lenses, 'near'), 'lenses.near')
  const rooms = new Set()
  for (const [key, view] of Object.entries(lenses)) {
    require(used.has(key) && view.anchorY + view.crop <= canvas.height, 'lenses.' + key)
    require(Object.hasOwn(headroom, view.headroom), 'lenses.' + key + '.headroom')
    rooms.add(view.headroom)
  }
  require(Object.keys(headroom).every(k => rooms.has(k)), 'headroom')
  const pairLens = layouts[1].lens
  require(layouts.every(({ lens }, i) => i === 1 || lens !== pairLens), 'layouts[1].lens')
  const base = lenses[pairLens]
  require(pair.chinY > base.anchorY && pair.chinY < base.anchorY + base.crop, 'pair.chinY')
  const ids = new Set(), labels = new Set()
  for (const a of actors) {
    require(!ids.has(a.id), 'actors.' + a.id)
    ids.add(a.id)
    for (const name of [a.name, ...a.aliases]) {
      require(!labels.has(name), 'actors.' + a.id + '.name')
      labels.add(name)
    }
    if (a.pairLeftPositions) checkPositions(a.pairLeftPositions, 2, a.id + '.pairLeftPositions')
    if (a.pairMaxHeightCqw !== undefined) require(a.pairMaxHeightCqw <= base.maxHeightCqw, a.id + '.pairMaxHeightCqw')
    if (a.nearFrame) require(a.nearFrame.anchorY + a.nearFrame.crop <= canvas.height, a.id + '.nearFrame')
    if (a.pairFrame) {
      const { anchorY, crop } = a.pairFrame
      require(anchorY < base.anchorY && anchorY + crop > pair.chinY &&
        anchorY + crop <= canvas.height, a.id + '.pairFrame')
    }
  }
  return input
}
