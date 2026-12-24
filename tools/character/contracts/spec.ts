import { isPlainObject, requirePositiveInt as positive } from './manifest-boundary.ts'

function object(raw: unknown, keys: string[]) {
  if (!isPlainObject(raw) || Object.keys(raw).length !== keys.length || keys.some(k => !Object.hasOwn(raw, k)))
    throw new Error('画幅字段不匹配 ' + keys.join(','))
  return raw
}

export function frameSpec(raw: unknown) {
  const r = object(raw, ['canvas', 'margin'])
  const size = object(r.canvas, ['width', 'height'])
  const canvas = { width: positive(size.width, 'width'), height: positive(size.height, 'height') }
  const margin = positive(r.margin, 'margin')
  if (2 * margin >= Math.min(canvas.width, canvas.height)) throw new Error('留白超限')
  return { canvas, margin }
}
export type FrameSpec = ReturnType<typeof frameSpec>
