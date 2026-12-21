import { isPlainObject, requireNonEmptyString as text } from '../contracts/manifest-boundary.ts'

// The reviewer owns the visual judgment. The host checks that the
// observation, applicable constraint and counter-explanation all survive.
export function designProof(raw: unknown) {
  if (!isPlainObject(raw)) throw new Error('缺少设计举证')
  const observed = text(raw.evidence, '可定位的画面证据')
  const rule = text(raw.requirement, '违反的要求或结构关系')
  const exclusion = text(raw.exclusion, '排除合理解释的依据')
  if (new Set([observed, rule, exclusion]).size !== 3) throw new Error('举证不能用相同文本代替不同依据')
  return [observed, '约束依据 · ' + rule, '排除合理解释 · ' + exclusion]
}
