import { psbFields, psbList, psbNumeric, readPsb, splicePsb, type PsbEdit, type Span, type Value } from './emote-psb.ts'

export type EarSide = 'L' | 'R'
export type EarRule =
  | { kind: 'donors', donors: readonly string[], times: readonly number[] }
  | { kind: 'self', sourceTime: number, consistentTimes: readonly number[], times: readonly number[] }
export type EarMesh = { raw: Buffer, values: readonly number[] }
export type EarDonor = Record<EarSide, EarMesh>

const earMetadata = /,追加_耳(?:奥|手前)?([LRＬＲ]),/
const bpCount = 32
const sides: readonly EarSide[] = ['L', 'R']

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function isFrameTime(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0 && value <= 65535
}

function uniqueTimes(value: unknown, path: string, allowEmpty: boolean): number[] {
  if (!Array.isArray(value) || (!allowEmpty && !value.length)) throw Error(path + ' 必须为帧位列表')
  const seen = new Set<number>()
  for (const item of value) {
    if (!isFrameTime(item) || seen.has(item)) throw Error(path + ' 帧位无效或重复')
    seen.add(item)
  }
  return [...seen]
}

export function validateEarRules(
  value: unknown,
  idleModels: ReadonlySet<string>,
  catalogModels: ReadonlySet<string>,
  safeId: (s: string) => string,
): Record<string, EarRule> {
  if (!isPlainObject(value)) throw Error('待机耳形配置无效')
  const entries = Object.entries(value).map(([rawId, rawRule]) => [safeId(rawId), rawRule] as const)
  const targetIds = new Set(entries.map(([id]) => id))
  const rules: Record<string, EarRule> = {}
  for (const [id, rawRule] of entries) {
    if (!idleModels.has(id)) throw Error('耳形配置型号未在待机映射中启用 ' + id)
    if (!isPlainObject(rawRule)) throw Error('耳形规则无效 ' + id)
    const keys = Object.keys(rawRule)
    if (Object.hasOwn(rawRule, 'donors')) {
      if (keys.length !== 2 || !Object.hasOwn(rawRule, 'times') ||
        !Array.isArray(rawRule.donors) || !rawRule.donors.length) {
        throw Error('耳形供体规则无效 ' + id)
      }
      const seen = new Set<string>()
      const donors = rawRule.donors.map(item => {
        if (typeof item !== 'string') throw Error('耳形供体型号无效 ' + id)
        const donor = safeId(item)
        if (donor === id || seen.has(donor) || !catalogModels.has(donor) || targetIds.has(donor)) {
          throw Error(`耳形供体型号无效 ${id} ← ${donor}`)
        }
        seen.add(donor)
        return donor
      })
      const times = uniqueTimes(rawRule.times, id + ' 耳形目标', false)
      rules[id] = { kind: 'donors', donors, times }
    } else if (Object.hasOwn(rawRule, 'sourceTime')) {
      if (keys.length !== 3 || !Object.hasOwn(rawRule, 'consistentTimes') || !Object.hasOwn(rawRule, 'times') ||
        !isFrameTime(rawRule.sourceTime)) {
        throw Error('耳形自拷贝规则无效 ' + id)
      }
      const sourceTime = rawRule.sourceTime
      const consistentTimes = uniqueTimes(rawRule.consistentTimes, id + ' 耳形一致校验帧', true)
      if (consistentTimes.includes(sourceTime)) throw Error(id + ' 耳形一致校验帧不能包含源帧')
      const times = uniqueTimes(rawRule.times, id + ' 耳形目标', false)
      const reserved = new Set([sourceTime, ...consistentTimes])
      if (times.some(t => reserved.has(t))) throw Error(id + ' 耳形目标帧与源帧或一致校验帧重叠')
      rules[id] = { kind: 'self', sourceTime, consistentTimes, times }
    } else {
      throw Error('耳形规则无效 ' + id)
    }
  }
  return rules
}

function integer(value: Value | undefined, path: string) {
  const n = psbNumeric(value)
  if (!n?.integer) throw Error(path + ' 必须为整数')
  return n.number
}

type EarFrame = {
  bpNode: Value[]
  span: Span
  raw: Buffer
  values: number[]
}

function readEarFrames(
  model: string,
  bytes: Buffer,
  root: Value,
  spans: WeakMap<object, Span>,
  neededTimes: readonly number[],
): Record<EarSide, Map<number, EarFrame>> {
  const obj = psbFields(psbFields(root, model + ' root').get('object'), model + ' object')
  const matched: { side: EarSide, layer: Map<string, Value> }[] = []
  const visited = new Set<object>()
  function walkLayers(items: Value[]) {
    if (visited.has(items)) return
    visited.add(items)
    for (const item of items) {
      if (!(item instanceof Map) || visited.has(item)) continue
      visited.add(item)
      const md = item.get('metadata'), lbl = item.get('label')
      if (typeof md === 'string' && typeof lbl === 'string' && lbl.includes('眉変形同期')) {
        const match = earMetadata.exec(md)
        if (match) matched.push({ side: match[1].normalize('NFKC') as EarSide, layer: item })
      }
      const children = item.get('children')
      if (Array.isArray(children)) walkLayers(children)
    }
  }
  for (const [, part] of obj) {
    if (!(part instanceof Map)) continue
    const motion = part.get('motion')
    if (!(motion instanceof Map)) continue
    for (const [, clip] of motion) {
      if (!(clip instanceof Map)) continue
      const layers = clip.get('layer')
      if (Array.isArray(layers)) walkLayers(layers)
    }
  }
  if (matched.length !== 2) throw Error(`${model} 眉形联动耳层数量异常（${matched.length}）`)
  const result: Partial<Record<EarSide, Map<number, EarFrame>>> = {}
  const wanted = new Set(neededTimes)
  for (const { side, layer } of matched) {
    if (result[side]) throw Error(`${model} 重复的 ${side} 侧耳层`)
    let cursor = layer
    let hops = 0
    while (cursor.get('label') !== 'face_eyebrow') {
      const children = psbList(cursor.get('children'), `${model} ${side} 耳层子链`)
      if (children.length !== 1 || ++hops > 32) throw Error(`${model} ${side} 耳层 face_eyebrow 链异常`)
      cursor = psbFields(children[0], `${model} ${side} 耳层子节点`)
    }
    const frames = psbList(cursor.get('frameList'), `${model} ${side} face_eyebrow frameList`)
    const byTime = new Map<number, EarFrame>()
    for (const entry of frames) {
      const frame = psbFields(entry, `${model} ${side} 关键帧`)
      const time = integer(frame.get('time'), `${model} ${side} 关键帧 time`)
      if (!wanted.has(time)) continue
      if (byTime.has(time)) throw Error(`${model} ${side} 关键帧重复 time=${time}`)
      const content = psbFields(frame.get('content'), `${model} ${side} t=${time} content`)
      const mesh = psbFields(content.get('mesh'), `${model} ${side} t=${time} mesh`)
      if (mesh.get('cc') !== null) throw Error(`${model} ${side} t=${time} mesh.cc 必须为空`)
      const bpNode = psbList(mesh.get('bp'), `${model} ${side} t=${time} mesh.bp`)
      if (bpNode.length !== bpCount) throw Error(`${model} ${side} t=${time} mesh.bp 长度必须为 ${bpCount}`)
      const values = bpNode.map((item, i) => {
        const n = psbNumeric(item)
        if (!n) throw Error(`${model} ${side} t=${time} mesh.bp[${i}] 非有限数值`)
        return n.number
      })
      const span = spans.get(bpNode)
      if (!span) throw Error(`${model} ${side} t=${time} 缺少 mesh.bp 字节区间`)
      byTime.set(time, { bpNode, span, raw: Buffer.from(bytes.subarray(span.start, span.end)), values })
    }
    for (const time of wanted) {
      if (!byTime.has(time)) throw Error(`${model} ${side} 缺少耳形关键帧 t=${time}`)
    }
    result[side] = byTime
  }
  if (!result.L || !result.R) throw Error(`${model} 缺少左右耳成对图层`)
  return { L: result.L, R: result.R }
}

function sameNumbers(a: readonly number[], b: readonly number[]) {
  return a.length === b.length && a.every((v, i) => v === b[i])
}

export function readEarDonors(
  donors: readonly { id: string, bytes: Buffer }[],
  times: readonly number[],
): EarDonor {
  if (!donors.length || !times.length) throw Error('耳形供体或帧位为空')
  let reference: EarDonor | undefined
  for (const { id, bytes } of donors) {
    const { root, spans } = readPsb(bytes)
    const frames = readEarFrames(id, bytes, root, spans, times)
    for (const side of sides) {
      const first = frames[side].get(times[0])!
      for (const time of times) {
        const current = frames[side].get(time)!
        if (!sameNumbers(current.values, first.values)) {
          throw Error(`耳形供体 ${id} ${side} 侧 t=${time} 与 t=${times[0]} 不一致`)
        }
      }
      if (reference && !sameNumbers(first.values, reference[side].values)) {
        throw Error(`耳形供体 ${id} ${side} 侧网格与首个供体不一致`)
      }
    }
    if (!reference) {
      reference = {
        L: { raw: frames.L.get(times[0])!.raw, values: frames.L.get(times[0])!.values },
        R: { raw: frames.R.get(times[0])!.raw, values: frames.R.get(times[0])!.values },
      }
    }
  }
  return reference!
}

export function planEars(model: string, source: Buffer, rule: EarRule, donor?: EarDonor) {
  if (rule.kind === 'donors' && !donor) throw Error(model + ' 缺少耳形供体数据')
  const needed = rule.kind === 'donors'
    ? rule.times
    : [...new Set([rule.sourceTime, ...rule.consistentTimes, ...rule.times])]
  let srcParsed: ReturnType<typeof readPsb>
  let srcFrames: Record<EarSide, Map<number, EarFrame>>
  try {
    srcParsed = readPsb(source)
    srcFrames = readEarFrames(model, source, srcParsed.root, srcParsed.spans, needed)
  } catch (error) {
    throw Error(`${model} 耳形网格检查失败 ${error instanceof Error ? error.message : error}`, { cause: error })
  }

  const edits: PsbEdit[] = []
  const expectedByNode = new Map<Value[], EarMesh>()
  for (const side of sides) {
    const byTime = srcFrames[side]
    let replacement: EarMesh
    if (rule.kind === 'donors') {
      replacement = donor![side]
    } else {
      const base = byTime.get(rule.sourceTime)!
      for (const time of rule.consistentTimes) {
        if (!sameNumbers(byTime.get(time)!.values, base.values)) {
          throw Error(`${model} ${side} 侧原始连接点 t=${time} 与 t=${rule.sourceTime} 不一致`)
        }
      }
      replacement = { raw: base.raw, values: base.values }
    }
    for (const time of rule.times) {
      const target = byTime.get(time)!
      if (target.span.shared) throw Error(`${model} ${side} 侧 t=${time} mesh.bp 存在共享引用`)
      if (sameNumbers(target.values, replacement.values)) {
        throw Error(`${model} ${side} 侧 t=${time} 耳形网格已与目标一致`)
      }
      edits.push({ start: target.span.start, end: target.span.end, data: replacement.raw })
      expectedByNode.set(target.bpNode, replacement)
    }
  }

  return {
    changes: edits.length,
    build() {
      return splicePsb(source, edits)
    },
    verify(output: Buffer) {
      let dst: ReturnType<typeof readPsb>
      try {
        dst = readPsb(output)
      } catch (error) {
        throw Error(`${model} 耳形回读失败 ${error instanceof Error ? error.message : error}`, { cause: error })
      }
      if (!source.subarray(56, srcParsed.header.root).equals(output.subarray(56, dst.header.root))) {
        throw Error(model + ' PSB 键表变化')
      }
      if (!source.subarray(srcParsed.header.strings, srcParsed.extraSizesEnd)
        .equals(output.subarray(dst.header.strings, dst.extraSizesEnd))) {
        throw Error(model + ' PSB 字符串表变化')
      }
      if (dst.header.extraData % 16 !== 0) throw Error(model + ' PSB 资源区未按 16 字节对齐')
      for (let i = dst.extraSizesEnd; i < dst.header.extraData; i++) {
        if (output[i] !== 0) throw Error(model + ' PSB 对齐填充非零')
      }
      if (!source.subarray(srcParsed.header.extraData).equals(output.subarray(dst.header.extraData))) {
        throw Error(model + ' PSB 贴图资源区变化')
      }
      if (srcParsed.chunks.length !== dst.chunks.length ||
        srcParsed.chunks.some((chunk, i) => !chunk.equals(dst.chunks[i]))) {
        throw Error(model + ' PSB 贴图资源变化')
      }

      const verified = new Set<Value[]>()
      const seen = new Map<object, object>()
      function compare(a: Value, b: Value) {
        if (Array.isArray(a)) {
          const expected = expectedByNode.get(a)
          if (expected) {
            if (!Array.isArray(b) || b.length !== bpCount) throw Error(model + ' 耳形目标结构异常')
            const dstSpan = dst.spans.get(b)
            if (!dstSpan || !output.subarray(dstSpan.start, dstSpan.end).equals(expected.raw)) {
              throw Error(model + ' 耳形目标字节与预期不符')
            }
            for (let i = 0; i < bpCount; i++) {
              const n = psbNumeric(b[i])
              if (!n || n.number !== expected.values[i]) throw Error(model + ' 耳形目标数值与预期不符')
            }
            verified.add(a)
            return
          }
          if (!Array.isArray(b) || a.length !== b.length) throw Error(model + ' PSB 非目标数组变化')
          if (seen.get(a) === b) return
          for (let i = 0; i < a.length; i++) compare(a[i], b[i])
          seen.set(a, b)
          return
        }
        if (a instanceof Map) {
          if (!(b instanceof Map) || a.size !== b.size) throw Error(model + ' PSB 非目标对象变化')
          if (seen.get(a) === b) return
          const aKeys = [...a.keys()], bKeys = [...b.keys()]
          for (let i = 0; i < aKeys.length; i++) {
            if (aKeys[i] !== bKeys[i]) throw Error(model + ' PSB 非目标字段名变化')
            compare(a.get(aKeys[i])!, b.get(bKeys[i])!)
          }
          seen.set(a, b)
          return
        }
        if (a === null || typeof a === 'string') {
          if (a !== b) throw Error(model + ' PSB 非目标标量变化')
          return
        }
        if ('resource' in a) {
          if (!b || typeof b !== 'object' || !('resource' in b) || a.resource !== b.resource) {
            throw Error(model + ' PSB 非目标资源索引变化')
          }
          return
        }
        if (!b || typeof b !== 'object' || !('number' in b) ||
          a.integer !== b.integer || !Object.is(a.number, b.number)) {
          throw Error(model + ' PSB 非目标数值变化')
        }
      }
      compare(srcParsed.root, dst.root)
      if (verified.size !== expectedByNode.size) throw Error(model + ' 耳形改动校验数量不足')
    },
  }
}
