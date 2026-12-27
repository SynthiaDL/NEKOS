import assert from 'node:assert/strict'
import { test } from 'node:test'
import { planEars, readEarDonors, validateEarRules, type EarRule } from './emote-ears.ts'
import { readPsb, splicePsb } from './emote-psb.ts'
import { planExpressions } from './emote-retime.ts'
import { safeId } from './import-emote.ts'
import { earGrid, syntheticEarPsb } from './fixtures/emote-psb.ts'

const tracks = ['平常', '笑み']
const waiting = '待机'

function makeEarFrames(grids: Record<number, number[]>) {
  return Object.entries(grids).map(([time, bp]) => ({ time: Number(time), bp }))
}

function readEarValues(psb: Buffer) {
  const { root } = readPsb(psb)
  const head = ((root as Map<string, unknown>).get('object') as Map<string, unknown>).get('head_parts') as Map<string, unknown>
  const base = (head.get('motion') as Map<string, unknown>).get('base') as Map<string, unknown>
  const rootLayer = (base.get('layer') as Map<string, unknown>[])[0]
  const children = rootLayer.get('children') as Map<string, unknown>[]
  const out: Record<'L' | 'R', Record<number, number[]>> = { L: {}, R: {} }
  for (const child of children) {
    const md = child.get('metadata')
    if (typeof md !== 'string') continue
    const side = md.includes('耳L') || md.includes('耳Ｌ') ? 'L' : 'R'
    const mid = (child.get('children') as Map<string, unknown>[])[0]
    const eb = (mid.get('children') as Map<string, unknown>[])[0]
    for (const f of eb.get('frameList') as Map<string, unknown>[]) {
      const t = (f.get('time') as { number: number }).number
      const bp = ((f.get('content') as Map<string, unknown>).get('mesh') as Map<string, unknown>).get('bp') as { number: number }[]
      out[side][t] = bp.map(n => n.number)
    }
  }
  return out
}

test('validateEarRules 校验供体与自拷贝规则并拒绝越界配置', () => {
  const idle = new Set(['chocola-a', 'vanilla-a', 'azuki-a', 'coconut-a', 'cinnamon-a', 'maple-a'])
  const catalog = new Set([...idle, 'azuki-b'])
  assert.deepEqual(validateEarRules({}, idle, catalog, safeId), {})
  const parsed = validateEarRules({
    'chocola-a': { donors: ['azuki-a', 'coconut-a'], times: [10, 11, 21, 31] },
    'cinnamon-a': { sourceTime: 10, consistentTimes: [11, 31], times: [21] },
    'maple-a': { sourceTime: 0, consistentTimes: [], times: [10, 11, 21, 31] },
  }, idle, catalog, safeId)
  assert.equal(parsed['chocola-a'].kind, 'donors')
  assert.equal(parsed['cinnamon-a'].kind, 'self')
  assert.equal(parsed['maple-a'].kind, 'self')

  for (const bad of [
    null,
    [],
    { 'azuki-b': { sourceTime: 0, consistentTimes: [], times: [10] } },
    { 'chocola-a': null },
    { 'chocola-a': { donors: [], times: [10] } },
    { 'chocola-a': { donors: ['chocola-a'], times: [10] } },
    { 'chocola-a': { donors: ['azuki-a', 'azuki-a'], times: [10] } },
    { 'chocola-a': { donors: ['missing-a'], times: [10] } },
    { 'chocola-a': { donors: ['azuki-a'], times: [10] }, 'azuki-a': { sourceTime: 0, consistentTimes: [], times: [10] } },
    { 'chocola-a': { donors: ['azuki-a'], times: [] } },
    { 'chocola-a': { donors: ['azuki-a'], times: [10, 10] } },
    { 'chocola-a': { donors: ['azuki-a'], times: [-1] } },
    { 'chocola-a': { donors: ['azuki-a'], times: [10.5] } },
    { 'chocola-a': { donors: ['azuki-a'], times: [10], extra: true } },
    { 'cinnamon-a': { sourceTime: 10, times: [21] } },
    { 'cinnamon-a': { sourceTime: 10, consistentTimes: [10, 11], times: [21] } },
    { 'cinnamon-a': { sourceTime: 10, consistentTimes: [11, 31], times: [10] } },
    { 'cinnamon-a': { sourceTime: 10, consistentTimes: [11, 31], times: [11] } },
    { 'cinnamon-a': { sourceTime: -1, consistentTimes: [], times: [21] } },
    { 'cinnamon-a': { unknown: 1 } },
  ]) {
    assert.throws(() => validateEarRules(bad, idle, catalog, safeId))
  }
})

test('供体对齐、自身单档与自身中性对齐均通过回读验证并可叠加表情改时', () => {
  const donorL = earGrid(1.1)
  const donorR = earGrid(2.2)
  const donorA = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 0: earGrid(0.1), 10: donorL, 11: donorL, 21: donorL, 31: donorL }),
    R: makeEarFrames({ 0: earGrid(0.2), 10: donorR, 11: donorR, 21: donorR, 31: donorR }),
    metaL: 'E-mote追加パーツ,追加_耳奥Ｌ,10,76',
    metaR: 'E-mote追加パーツ,追加_耳手前Ｒ,11,76',
  })
  const donorB = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 0: earGrid(0.3), 10: donorL, 11: donorL, 21: donorL, 31: donorL }),
    R: makeEarFrames({ 0: earGrid(0.4), 10: donorR, 11: donorR, 21: donorR, 31: donorR }),
  })
  const donor = readEarDonors([{ id: 'azuki-a', bytes: donorA }, { id: 'coconut-a', bytes: donorB }], [10, 11, 21, 31])

  // Target uses compact zero integers so replacing with doubles expands byte lengths significantly.
  const target = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 0: earGrid(0.5), 10: earGrid(3.1, true), 11: earGrid(3.2, true), 21: earGrid(3.3, true), 31: earGrid(3.4, true), 40: earGrid(3.5) }),
    R: makeEarFrames({ 0: earGrid(0.6), 10: earGrid(4.1, true), 11: earGrid(4.2, true), 21: earGrid(4.3, true), 31: earGrid(4.4, true), 40: earGrid(4.5) }),
  })
  const snapshot = Buffer.from(target)
  const donorRule: EarRule = { kind: 'donors', donors: ['azuki-a', 'coconut-a'], times: [10, 11, 21, 31] }
  const job = planEars('vanilla-a', target, donorRule, donor)
  assert.equal(job.changes, 8)
  const aligned = job.build()
  job.verify(aligned)
  assert.deepEqual(target, snapshot)
  assert.equal(readPsb(aligned).header.extraData % 16, 0)
  assert.notEqual(aligned.length, target.length)
  const afterDonor = readEarValues(aligned)
  for (const t of [10, 11, 21, 31]) {
    assert.deepEqual(afterDonor.L[t], donorL)
    assert.deepEqual(afterDonor.R[t], donorR)
  }
  assert.deepEqual(afterDonor.L[0], earGrid(0.5))
  assert.deepEqual(afterDonor.L[40], earGrid(3.5))
  // Re-running on already-aligned output must fail.
  assert.throws(() => planEars('vanilla-a', aligned, donorRule, donor), /已与目标一致/)
  // Composes cleanly with expression retiming (31 -> 25).
  const retime = planExpressions('vanilla-a', aligned, tracks, waiting)
  const combined = retime.build()
  retime.verify(combined)

  // Cinnamon-style self-copy: 10/11/31 already consistent, replace 21 with 10.
  const cin10L = earGrid(5.1), cin10R = earGrid(6.1)
  const cinnamon = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 0: earGrid(5.0), 10: cin10L, 11: cin10L, 21: earGrid(5.9, true), 31: cin10L }),
    R: makeEarFrames({ 0: earGrid(6.0), 10: cin10R, 11: cin10R, 21: earGrid(6.9, true), 31: cin10R }),
  })
  const cinRule: EarRule = { kind: 'self', sourceTime: 10, consistentTimes: [11, 31], times: [21] }
  const cinJob = planEars('cinnamon-a', cinnamon, cinRule)
  assert.equal(cinJob.changes, 2)
  const cinOut = cinJob.build()
  cinJob.verify(cinOut)
  assert.deepEqual(readEarValues(cinOut).L[21], cin10L)
  assert.deepEqual(readEarValues(cinOut).R[21], cin10R)

  // Maple-style self-copy: replace 10/11/21/31 with neutral frame 0.
  const map0L = earGrid(7.0), map0R = earGrid(8.0)
  const maple = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 0: map0L, 10: earGrid(7.1), 11: earGrid(7.2), 21: earGrid(7.3), 31: earGrid(7.4) }),
    R: makeEarFrames({ 0: map0R, 10: earGrid(8.1), 11: earGrid(8.2), 21: earGrid(8.3), 31: earGrid(8.4) }),
  })
  const mapRule: EarRule = { kind: 'self', sourceTime: 0, consistentTimes: [], times: [10, 11, 21, 31] }
  const mapJob = planEars('maple-a', maple, mapRule)
  assert.equal(mapJob.changes, 8)
  const mapOut = mapJob.build()
  mapJob.verify(mapOut)
  for (const t of [10, 11, 21, 31]) {
    assert.deepEqual(readEarValues(mapOut).L[t], map0L)
    assert.deepEqual(readEarValues(mapOut).R[t], map0R)
  }
})

test('拒绝不一致供体、不一致原始连接点、共享耳层、异常结构与篡改回读', () => {
  const g1 = earGrid(1.1), g2 = earGrid(2.2), g3 = earGrid(3.3)
  const goodDonor = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 10: g1, 11: g1 }),
    R: makeEarFrames({ 10: g2, 11: g2 }),
  })
  const badDonorSelf = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 10: g1, 11: g3 }),
    R: makeEarFrames({ 10: g2, 11: g2 }),
  })
  const badDonorPeer = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 10: g3, 11: g3 }),
    R: makeEarFrames({ 10: g2, 11: g2 }),
  })
  assert.throws(() => readEarDonors([{ id: 'a', bytes: badDonorSelf }], [10, 11]), /不一致/)
  assert.throws(() => readEarDonors([{ id: 'a', bytes: goodDonor }, { id: 'b', bytes: badDonorPeer }], [10, 11]), /不一致/)

  // Inconsistent original junction (cinnamon 10 != 31).
  const badJunction = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 10: g1, 11: g1, 21: g3, 31: g2 }),
    R: makeEarFrames({ 10: g2, 11: g2, 21: g3, 31: g2 }),
  })
  assert.throws(() => planEars('cinnamon-a', badJunction, {
    kind: 'self', sourceTime: 10, consistentTimes: [11, 31], times: [21],
  }), /原始连接点/)

  // Non-null cc and wrong bp count.
  const badCc = syntheticEarPsb(tracks, waiting, {
    L: [{ time: 0, bp: g1 }, { time: 10, bp: g2, cc: 1 }],
    R: [{ time: 0, bp: g1 }, { time: 10, bp: g2 }],
  })
  assert.throws(() => planEars('m', badCc, { kind: 'self', sourceTime: 0, consistentTimes: [], times: [10] }), /mesh\.cc/)

  const badBpLen = syntheticEarPsb(tracks, waiting, {
    L: [{ time: 0, bp: g1 }, { time: 10, bp: g2.slice(0, 31) }],
    R: [{ time: 0, bp: g1 }, { time: 10, bp: g2 }],
  })
  assert.throws(() => planEars('m', badBpLen, { kind: 'self', sourceTime: 0, consistentTimes: [], times: [10] }), /mesh\.bp 长度/)

  // Shared bp (interned in dictionary) or shared ancestor container must be rejected.
  const sharedBp = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 0: g1, 10: g2 }),
    R: makeEarFrames({ 0: g1, 10: g2 }),
  }, 31, obj => {
    const head = obj.head_parts as { motion: { base: { layer: { children: { children?: { children: { frameList: { content: { mesh: Record<string, unknown> } }[] }[] }[] }[] }[] } } }
    const mesh = head.motion.base.layer[0].children[2].children![0].children[0].frameList[1].content.mesh
    mesh.alias = mesh.bp
  })
  assert.throws(() => planEars('m', sharedBp, { kind: 'self', sourceTime: 0, consistentTimes: [], times: [10] }), /共享/)

  // Verify rejects extra metadata mutation and texture mutation.
  const base = syntheticEarPsb(tracks, waiting, {
    L: makeEarFrames({ 0: g1, 10: g2 }),
    R: makeEarFrames({ 0: g1, 10: g2 }),
  })
  const rule: EarRule = { kind: 'self', sourceTime: 0, consistentTimes: [], times: [10] }
  const job = planEars('m', base, rule)
  const out = job.build()
  job.verify(out)
  const badTex = Buffer.from(out)
  badTex[badTex.length - 1] ^= 1
  assert.throws(() => job.verify(badTex), /贴图资源/)
  const drift = planExpressions('m', out, tracks, waiting).build()
  assert.throws(() => job.verify(drift), /非目标数值变化/)

  // Direct splicePsb rejects invalid edit ranges or unmatched spans.
  assert.throws(() => splicePsb(base, []), /edits/)
  assert.throws(() => splicePsb(base, [{ start: 0, end: 10, data: Buffer.of(1) }]), /edit range/)
})
