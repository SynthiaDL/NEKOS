import {
  ACTOR_ID_RE,
  isPlainObject,
  requireNonEmptyString as text,
  requirePositiveInt as positive,
  requireNonNegInt as integer,
} from './manifest-boundary.ts'

function object(raw: unknown, keys: string[]) {
  if (
    !isPlainObject(raw) ||
    Object.keys(raw).some((k) => !keys.includes(k)) ||
    keys.some((k) => !Object.hasOwn(raw, k))
  )
    throw new Error('矩阵字段不匹配 ' + keys.join(','))
  return raw
}
function list(v: unknown, label: string): unknown[] {
  if (!Array.isArray(v)) throw new Error('缺少数组 ' + label)
  return v
}
function distinct<T>(values: T[], key: (t: T) => string) {
  const ids = values.map(key)
  if (new Set(ids).size !== ids.length) throw new Error('矩阵条目重复')
  return values
}
function strings(v: unknown, label: string) {
  return distinct(
    list(v, label).map((x) => text(x, label)),
    (k) => k,
  )
}
function axis(raw: unknown, keys: string[]) {
  const entries = distinct(
    list(raw, 'axis').map((item) => {
      const obj = object(item, ['id', 'label', 'brief', ...keys])
      const id = text(obj.id, 'id')
      if (!/^[a-z][a-z0-9-]*$/.test(id) || id === 'constructor') throw new Error('矩阵标识非法 ' + id)
      return { id, label: text(obj.label, 'label'), brief: text(obj.brief, 'brief'), obj }
    }),
    (v) => v.id,
  )
  if (!entries.length) throw new Error('空矩阵')
  return entries
}
export function actorSpec(raw: unknown) {
  const r = object(raw, [
    'actorId',
    'name',
    'identity',
    'canvas',
    'background',
    'margin',
    'primary',
    'poses',
    'outfits',
    'optional',
    'expressions',
    'accessories',
  ])
  const actorId = text(r.actorId, 'actorId')
  if (!ACTOR_ID_RE.test(actorId)) throw new Error('角色 ID 无效')
  const size = object(r.canvas, ['width', 'height'])
  const canvas = { width: positive(size.width, 'width'), height: positive(size.height, 'height') }
  const margin = positive(r.margin, 'margin')
  if (2 * margin >= Math.min(canvas.width, canvas.height)) throw new Error('留白超限')
  const background = list(r.background, 'background').map((v) => integer(v, 'RGB'))
  if (background.length !== 3 || background.some((x) => x > 255)) throw new Error('非法背景色')
  const outfits = axis(r.outfits, []).map(({ id, label, brief }) => ({ id, label, brief }))
  const poses = axis(r.poses, ['coverage'])
  const optional = strings(r.optional, 'optional')
  const all = poses.flatMap(({ id, label, brief, obj }) => {
    const row = object(
      obj.coverage,
      outfits.map((o) => o.id),
    )
    return outfits.map((outfit) => {
      const kind = row[outfit.id]
      if (kind !== 'required' && kind !== 'optional' && kind !== 'forbidden') throw new Error('非法覆盖属性')
      const cell = id + '_' + outfit.id
      return {
        id: cell,
        pose: { id, label, brief },
        outfit,
        kind: String(kind),
        selected: kind === 'required' || (kind === 'optional' && optional.includes(cell)),
      }
    })
  })
  for (const id of optional)
    if (!all.some((c) => c.id === id && c.kind === 'optional')) throw new Error('未授权的可选组合 ' + id)
  const cells = all
    .filter((c) => c.selected)
    .sort((a, b) => Number(a.kind === 'optional') - Number(b.kind === 'optional'))
  const primary = text(r.primary, 'primary')
  if (!cells.some((c) => c.id === primary && c.kind === 'required')) throw new Error('标准姿势须为必需项')
  const expressions = strings(r.expressions, 'expressions')
  const accessories = strings(r.accessories, 'accessories')
  if (!expressions.length) throw new Error('须声明表情')
  return {
    actorId,
    name: text(r.name, 'name'),
    identity: text(r.identity, 'identity'),
    canvas,
    margin,
    background,
    primary,
    all,
    cells,
    expressions,
    accessories,
  }
}
export type ActorSpec = ReturnType<typeof actorSpec>
export type Cell = ActorSpec['cells'][number]
