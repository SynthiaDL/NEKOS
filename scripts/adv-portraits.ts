// Build boundary shared by Cargo, the Web client and standalone previews.
// Keep the schema compiler out of the browser bundle.
import { Ajv, type AnySchema } from 'ajv'
import type { PortraitCatalog } from '../src/cli/repl/web/frontend/adv/portraits.ts'
import { isCurveLift, isLift, isTimelineName, SPECIAL_EYE_SLOTS, type Lift } from '../src/cli/repl/web/frontend/adv/idle-format.ts'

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
const lens = object({ ...crop, maxHeightCqw: positive, headroom: label })
const actorId = { type: 'string', pattern: '^[a-z]+$' }
const actor = object({
  id: actorId, name: label,
  aliases: { type: 'array', items: label }, groupLayer: integer,
  pairFrame: object(crop), nearFrame: object(crop), pairLeftPositions: positions, pairMaxHeightCqw: positive
}, ['id', 'name', 'aliases', 'groupLayer'])
const ajv = new Ajv({ strict: true })
const expressionId = {type: 'string', pattern: '^[a-z][a-z0-9_]{0,63}$'}
const valid = ajv.compile<PortraitCatalog>(object({
  expressions: object({
    neutral: expressionId,
    labels: {type: 'object', propertyNames: expressionId, additionalProperties: label},
    overrides: {
      type: 'object',
      propertyNames: actorId,
      additionalProperties: {
        type: 'object',
        minProperties: 1,
        propertyNames: expressionId,
        additionalProperties: label
      }
    },
    eyes: object({
      labels: {type: 'object', propertyNames: expressionId, additionalProperties: label},
      actors: {
        type: 'object',
        propertyNames: actorId,
        additionalProperties: {type: 'array', minItems: 1, items: expressionId}
      },
      overrides: {
        type: 'object',
        propertyNames: actorId,
        additionalProperties: {
          type: 'object',
          minProperties: 1,
          propertyNames: expressionId,
          additionalProperties: label
        }
      }
    })
  }),
  canvas: object({ width: dimension, height: dimension }),
  motion: object({ enterCqw: positive, exitCqw: positive, liftCqh: positive }),
  pair: object({ chinY: integer, clearancePx: positive }),
  headroom: { type: 'object', additionalProperties: headroom },
  lenses: { type: 'object', additionalProperties: lens },
  layouts: { type: 'array', minItems: 2, items: object({ positions, lens: label }) },
  actors: { type: 'array', items: actor }
}))

const MAX_EXPRESSIONS = 64
const MAX_EXPRESSION_EYES = 32
const MAX_EXPRESSION_LABEL_CHARS = 128

export function checkPortraitCatalog(input: unknown) {
  if (!valid(input)) throw new TypeError('立绘清单 ' + ajv.errorsText(valid.errors))
  const { canvas, pair, headroom, lenses, layouts, actors } = input
  function require(ok: boolean, field: string) {
    if (!ok) throw new TypeError('立绘清单 ' + field)
  }
  const validLabel = (text: string) => text.trim() === text &&
    Array.from(text).length <= MAX_EXPRESSION_LABEL_CHARS &&
    !/[\p{Cc}\p{Cs}]/u.test(text)
  const {neutral, labels: descriptions, overrides, eyes} = input.expressions
  const entries = Object.values(descriptions)
  require(entries.length <= MAX_EXPRESSIONS, 'expressions.labels')
  require(Object.hasOwn(descriptions, neutral), 'expressions.neutral')
  require(entries.every(validLabel), 'expressions.labels')
  const eyeLabels = Object.values(eyes.labels)
  require(eyeLabels.length <= MAX_EXPRESSION_EYES, 'expressions.eyes.labels')
  require(eyeLabels.every(validLabel), 'expressions.eyes.labels')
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
      require(!/[\p{Cc}\p{Cs}]/u.test(name) && !labels.has(name), 'actors.' + a.id + '.name')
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
  for (const [id, actorOverrides] of Object.entries(overrides)) {
    const items = Object.entries(actorOverrides)
    require(ids.has(id) && items.length > 0, 'expressions.overrides.' + id)
    for (const [exprId, text] of items) {
      require(
        Object.hasOwn(descriptions, exprId) && validLabel(text) && text !== descriptions[exprId],
        'expressions.overrides.' + id + '.' + exprId
      )
    }
  }
  const usedEyes = new Set<string>()
  for (const [id, list] of Object.entries(eyes.actors)) {
    require(ids.has(id) && list.length > 0, 'expressions.eyes.actors.' + id)
    const seen = new Set<string>()
    for (const eyeId of list) {
      require(
        Object.hasOwn(eyes.labels, eyeId) && !seen.has(eyeId),
        'expressions.eyes.actors.' + id + '.' + eyeId
      )
      seen.add(eyeId)
      usedEyes.add(eyeId)
    }
  }
  require(usedEyes.size === Object.keys(eyes.labels).length, 'expressions.eyes.labels')
  for (const [id, actorOverrides] of Object.entries(eyes.overrides)) {
    const items = Object.entries(actorOverrides)
    const allowed = Object.hasOwn(eyes.actors, id) ? eyes.actors[id] : undefined
    require(allowed !== undefined && items.length > 0, 'expressions.eyes.overrides.' + id)
    for (const [eyeId, text] of items) {
      require(
        allowed!.includes(eyeId) && validLabel(text) && text !== eyes.labels[eyeId],
        'expressions.eyes.overrides.' + id + '.' + eyeId
      )
    }
  }
  return input
}

type ExpressionTracks = {
  models: Record<string, string>
  tracks: Record<string, string>
  eyes: Record<string, Record<string, number>>
  lifts: {actors: string[], motion: unknown}[]
}
const validTracks = ajv.compile<ExpressionTracks>(object({
  lifts: {type: 'array', items: object({
    actors: {type: 'array', minItems: 1, items: actorId},
    motion: {}
  })},
  models: {type: 'object', additionalProperties: {type: 'string', maxLength: 100, pattern: '^[a-z]+(?:-[a-z0-9]+)+$'}},
  tracks: {type: 'object', additionalProperties: {type: 'string'}},
  eyes: {
    type: 'object',
    propertyNames: actorId,
    additionalProperties: {
      type: 'object',
      minProperties: 1,
      propertyNames: expressionId,
      additionalProperties: {type: 'integer', enum: [...SPECIAL_EYE_SLOTS]}
    }
  }
}))

// Only the public projection goes to /content.json, including in standalone previews.
export function readPortraitManifest(input: unknown) {
  if (!input || typeof input !== 'object' || Array.isArray(input) || !Object.hasOwn(input, 'expressionTracks')) {
    throw Error('缺少立绘表情映射')
  }
  const {expressionTracks, ...layout} = input as Record<string, unknown>
  const portraits = checkPortraitCatalog(layout)
  if (expressionTracks === null) return {portraits, binding: null}
  if (!validTracks(expressionTracks)) throw Error('立绘表情映射 ' + ajv.errorsText(validTracks.errors))
  const {models, tracks, eyes} = expressionTracks
  const labels = Object.keys(portraits.expressions.labels)
  const eyeActors = Object.entries(portraits.expressions.eyes.actors)
  const eyesValid = Object.keys(eyes).length === eyeActors.length && eyeActors.every(([actorId, expected]) => {
    if (!Object.hasOwn(eyes, actorId)) return false
    const slots = eyes[actorId]
    const used = new Set<number>()
    return Object.keys(slots).length === expected.length && expected.every(eyeId => {
      if (!Object.hasOwn(slots, eyeId)) return false
      const slot = slots[eyeId]
      if (used.has(slot)) return false
      used.add(slot)
      return true
    })
  })
  if (Object.keys(models).length !== portraits.actors.length ||
      portraits.actors.some(({id}) => !Object.hasOwn(models, id) || !models[id].startsWith(id + '-')) ||
      Object.keys(tracks).length !== labels.length ||
      labels.some(id => !Object.hasOwn(tracks, id) || !isTimelineName(tracks[id])) ||
      new Set(Object.values(tracks)).size !== labels.length ||
      !eyesValid) throw Error('立绘清单型号、表情主轨或特殊眼型映射无效')
  const lifts = new Map<string, Lift>()
  for (const {actors, motion} of expressionTracks.lifts) {
    if (!isLift(motion) || (!isCurveLift(motion) && Object.values(tracks).includes(motion.timeline))) {
      throw Error('立绘清单微跳动作无效')
    }
    for (const id of actors) {
      if (!Object.hasOwn(models, id) || lifts.has(id)) throw Error('立绘清单微跳角色重复或未知 ' + id)
      lifts.set(id, motion)
    }
  }
  if (lifts.size !== Object.keys(models).length) throw Error('立绘清单缺少微跳角色')
  return {portraits, binding: {models, tracks, eyes, lifts}}
}
