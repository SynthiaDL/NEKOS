// Read the Pure PSB v4 subset used by the reviewed EMS models. Keep the
// binary layout intact, including packed values, resource indices and padding.
// Only an unshared, signed one-byte integer can become an equal-width edit
// location; variable-width node replacements rebuild only unshared ancestors.
export type Numeric = { number: number, integer: boolean, byte?: number }
export type Value = null | string | Numeric | Value[] | Map<string, Value> | { resource: number }
export type Span = { start: number, end: number, shared: boolean }
export type PsbEdit = { start: number, end: number, data: Buffer }
export type PsbHeader = {
  names: number
  strings: number
  text: number
  offsets: number
  sizes: number
  data: number
  root: number
  extraOffsets: number
  extraSizes: number
  extraData: number
}

export function psbFields(value: Value | undefined, path: string): Map<string, Value> {
  if (!(value instanceof Map)) throw Error(path + ' 缺少对象')
  return value
}

export function psbList(value: Value | undefined, path: string): Value[] {
  if (!Array.isArray(value)) throw Error(path + ' 缺少列表')
  return value
}

export function psbNumeric(value: Value | undefined): Numeric | undefined {
  if (value && typeof value === 'object' && 'number' in value && Number.isFinite(value.number)) return value
}

function requirePsb(ok: boolean, field: string): asserts ok {
  if (!ok) throw Error('Pure PSB 结构无效 ' + field)
}

const utf8 = new TextDecoder('utf-8', {fatal: true, ignoreBOM: true})

function headerChecksum(bytes: Buffer) {
  // PSB header Adler-32 excludes the signature, version and checksum itself.
  let a = 1, b = 0
  for (let i = 8; i < 40; i++) {
    a = (a + bytes[i]) % 65521
    b = (b + a) % 65521
  }
  for (let i = 44; i < 56; i++) {
    a = (a + bytes[i]) % 65521
    b = (b + a) % 65521
  }
  return a + b * 65536
}

function parseHeader(bytes: Buffer): PsbHeader {
  requirePsb(bytes.length >= 56 && bytes.toString('latin1', 0, 4) === 'PSB\0' &&
    bytes.readUInt32LE(4) === 4 && bytes.readUInt32LE(8) === 56, 'v4')
  const [, , , names, strings, text, offsets, sizes, data, root, checksum,
    extraOffsets, extraSizes, extraData] = Array.from({length: 14}, (_, i) => bytes.readUInt32LE(i * 4))
  requirePsb(checksum === headerChecksum(bytes) && names === 56 && names < root && root < strings &&
    strings < text && text < extraOffsets && extraOffsets < extraSizes && extraSizes < extraData &&
    extraData <= offsets && offsets < sizes && sizes < data && data <= bytes.length, 'header')
  return {names, strings, text, offsets, sizes, data, root, extraOffsets, extraSizes, extraData}
}

// Packed unsigned vectors prefix the count and the entries with their widths.
function readVector(bytes: Buffer, start: number, limit: number) {
  requirePsb(start < limit, 'vector')
  const n = bytes[start] - 0x0c
  requirePsb(n >= 1 && n <= 4 && start + n + 2 <= limit, 'vector count')
  const count = bytes.readUIntLE(start + 1, n)
  const width = bytes[start + 1 + n] - 0x0c
  const first = start + 2 + n, end = first + count * width
  requirePsb(count <= 65536 && (width >= 1 && width <= 4 || !count && !width) && end <= limit, 'vector')
  const values = Array.from({length: count}, (_, i) => bytes.readUIntLE(first + i * width, width))
  return {values, end}
}

function encodeVector(values: readonly number[]) {
  const count = values.length
  requirePsb(count <= 65536, 'vector count')
  const countWidth = count <= 0xff ? 1 : count <= 0xffff ? 2 : 3
  let maxVal = 0
  for (const value of values) {
    requirePsb(Number.isInteger(value) && value >= 0 && value <= 0xffffffff, 'vector value')
    if (value > maxVal) maxVal = value
  }
  const valWidth = count === 0 ? 0 : maxVal <= 0xff ? 1 : maxVal <= 0xffff ? 2 : maxVal <= 0xffffff ? 3 : 4
  const out = Buffer.allocUnsafe(2 + countWidth + count * valWidth)
  out[0] = 0x0c + countWidth
  out.writeUIntLE(count, 1, countWidth)
  out[1 + countWidth] = 0x0c + valWidth
  const base = 2 + countWidth
  for (let i = 0; i < count; i++) out.writeUIntLE(values[i], base + i * valWidth, valWidth)
  return out
}

export function readPsb(bytes: Buffer) {
  const header = parseHeader(bytes)
  const {names, strings, text, offsets, sizes, data, root, extraOffsets, extraSizes, extraData} = header

  function resources(indices: number, lengths: number, base: number, limit: number) {
    const starts = readVector(bytes, indices, lengths), lens = readVector(bytes, lengths, base)
    requirePsb(starts.values.length === lens.values.length, 'resources')
    let previousEnd = base
    const chunks = starts.values.map((offset, i) => {
      const end = base + offset + lens.values[i]
      requirePsb(base + offset >= previousEnd && end <= limit, 'resource ' + i)
      previousEnd = end
      return bytes.subarray(base + offset, end)
    })
    return {chunks, lengthsEnd: lens.end}
  }
  const {chunks} = resources(offsets, sizes, data, bytes.length)
  const extra = resources(extraOffsets, extraSizes, extraData, offsets)
  requirePsb(!extra.chunks.length, 'extra resources')

  // Object keys point to terminal nodes of a double-array trie. Walk toward
  // the root, bounding the walk even for a cyclic or malformed parent table.
  const bases = readVector(bytes, names, root)
  const parents = readVector(bytes, bases.end, root)
  const terminals = readVector(bytes, parents.end, root)
  requirePsb(terminals.end === root, 'names')
  const keys = terminals.values.map((terminal, index) => {
    let node = parents.values[terminal]
    requirePsb(bases.values[terminal] === index && bases.values[node] === terminal, 'name index')
    const reversed: number[] = []
    while (node !== 0) {
      const parent = parents.values[node], byte = node - bases.values[parent]
      requirePsb(byte > 0 && byte <= 255 && reversed.length < 512, 'name')
      reversed.push(byte)
      node = parent
    }
    return utf8.decode(Uint8Array.from(reversed.reverse()))
  })
  requirePsb(new Set(keys).size === keys.length, 'duplicate names')
  const labels = readVector(bytes, strings, text).values.map(offset => {
    const start = text + offset
    const length = bytes.subarray(start, Math.min(start + 4096, extraOffsets)).indexOf(0)
    requirePsb(length >= 0, 'string')
    return utf8.decode(bytes.subarray(start, start + length))
  })

  // Every value must occupy exactly its own span. Validate all children,
  // including siblings outside metadata, so no out-of-range reference can
  // reach into an expression. Some models pack siblings out of key order
  // and intern equal values within a container.
  const spans = new WeakMap<object, Span>()
  let budget = 500_000
  function read(start: number, end: number, depth: number, shared: boolean): Value {
    requirePsb(depth <= 128 && start < end, 'entry')
    const tag = bytes[start], pos = start + 1, width = end - pos
    const record = <T extends object>(node: T) => {
      spans.set(node, {start, end, shared})
      return node
    }
    if (tag === 0x01 && !width) return null
    if (tag >= 0x04 && tag <= 0x09 && width === tag - 0x04) {
      return record({number: width ? bytes.readIntLE(pos, width) : 0, integer: true,
        byte: !shared && width === 1 ? pos : undefined})
    }
    if (tag === 0x1d && !width) return record({number: 0, integer: false})
    if (tag === 0x1e && width === 4) return record({number: bytes.readFloatLE(pos), integer: false})
    if (tag === 0x1f && width === 8) return record({number: bytes.readDoubleLE(pos), integer: false})
    if (tag >= 0x15 && tag <= 0x18 && width === tag - 0x14) {
      const index = bytes.readUIntLE(pos, width)
      requirePsb(index < labels.length, 'string index')
      return labels[index]
    }
    if (tag >= 0x19 && tag <= 0x1c && width === tag - 0x18) {
      const resource = bytes.readUIntLE(pos, width)
      requirePsb(resource < chunks.length, 'resource index')
      return record({resource})
    }
    requirePsb(tag === 0x20 || tag === 0x21, 'value @' + start)
    const names = tag === 0x21 ? readVector(bytes, pos, end) : null
    const offsets = readVector(bytes, names?.end ?? pos, end)
    const order = offsets.values, base = offsets.end
    budget -= order.length
    requirePsb(budget >= 0 && (!names || names.values.length === order.length), 'container')
    const sorted = order.toSorted((x, y) => x - y)
    requirePsb(sorted.length ? sorted[0] === 0 && base + sorted[sorted.length - 1] < end
      : base === end, 'offsets')
    const children = new Map<number, Value>()
    for (let i = 0; i < sorted.length; i++) {
      const at = sorted[i]
      if (at === sorted[i + 1]) continue
      const until = i + 1 < sorted.length ? base + sorted[i + 1] : end
      children.set(at, read(base + at, until, depth + 1, shared || at === sorted[i - 1]))
    }
    if (!names) return record(order.map(at => children.get(at)!))
    const fields = new Map<string, Value>()
    names.values.forEach((key, i) => {
      requirePsb(key < keys.length && (!i || key > names.values[i - 1]), 'dictionary')
      fields.set(keys[key], children.get(order[i])!)
    })
    return record(fields)
  }
  return {root: read(root, strings, 0, false), chunks, spans, header, extraSizesEnd: extra.lengthsEnd}
}

// Replace unshared node spans inside the root tree while copying untouched
// subtrees, name tries, string tables and resource payloads verbatim.
export function splicePsb(bytes: Buffer, edits: readonly PsbEdit[]) {
  requirePsb(edits.length > 0, 'edits')
  const header = parseHeader(bytes)
  const {strings, text, offsets, sizes, data, root, extraOffsets, extraSizes, extraData} = header
  const extraStarts = readVector(bytes, extraOffsets, extraSizes)
  const extraLens = readVector(bytes, extraSizes, extraData)
  requirePsb(!extraStarts.values.length && !extraLens.values.length, 'extra resources')
  for (let i = extraLens.end; i < extraData; i++) requirePsb(bytes[i] === 0, 'extra padding')

  const sortedEdits = edits.toSorted((a, b) => a.start - b.start)
  const editByStart = new Map<number, PsbEdit>()
  for (let i = 0; i < sortedEdits.length; i++) {
    const edit = sortedEdits[i]
    requirePsb(edit.data.length > 0 && edit.start >= root && edit.start < edit.end && edit.end <= strings &&
      (!i || sortedEdits[i - 1].end <= edit.start), 'edit range')
    editByStart.set(edit.start, edit)
  }

  let consumed = 0
  let budget = 500_000
  const hasEditIn = (start: number, end: number) => sortedEdits.some(e => e.start >= start && e.start < end)

  function rebuild(start: number, end: number, depth: number, shared: boolean): Buffer {
    requirePsb(depth <= 128 && start < end, 'entry')
    const exact = editByStart.get(start)
    if (exact) {
      requirePsb(exact.end === end && !shared, 'edit @' + start)
      consumed++
      return exact.data
    }
    if (!hasEditIn(start, end)) return bytes.subarray(start, end)
    requirePsb(!shared, 'shared container @' + start)
    const tag = bytes[start], pos = start + 1
    requirePsb(tag === 0x20 || tag === 0x21, 'edit target @' + start)
    const nameVec = tag === 0x21 ? readVector(bytes, pos, end) : null
    const offVec = readVector(bytes, nameVec?.end ?? pos, end)
    const order = offVec.values, base = offVec.end
    budget -= order.length
    requirePsb(budget >= 0 && (!nameVec || nameVec.values.length === order.length), 'container')
    const sorted = order.toSorted((x, y) => x - y)
    requirePsb(sorted.length ? sorted[0] === 0 && base + sorted[sorted.length - 1] < end
      : base === end, 'offsets')
    const counts = new Map<number, number>()
    for (const at of order) counts.set(at, (counts.get(at) ?? 0) + 1)
    const slotOffsets = new Map<number, number>()
    const slotBufs: Buffer[] = []
    let cursor = 0
    for (let i = 0; i < sorted.length; i++) {
      const at = sorted[i]
      if (at === sorted[i + 1]) continue
      const until = i + 1 < sorted.length ? base + sorted[i + 1] : end
      slotOffsets.set(at, cursor)
      const child = rebuild(base + at, until, depth + 1, shared || counts.get(at)! > 1)
      slotBufs.push(child)
      cursor += child.length
    }
    const newOrder = order.map(at => slotOffsets.get(at)!)
    const parts: Buffer[] = [Buffer.of(tag)]
    if (nameVec) parts.push(bytes.subarray(pos, nameVec.end))
    parts.push(encodeVector(newOrder), ...slotBufs)
    return Buffer.concat(parts)
  }

  const newRoot = rebuild(root, strings, 0, false)
  requirePsb(consumed === sortedEdits.length, 'unmatched edit')
  const deltaRoot = newRoot.length - (strings - root)
  const middle = bytes.subarray(strings, extraLens.end)
  const newExtraSizesEnd = root + newRoot.length + middle.length
  const alignPad = (16 - (newExtraSizesEnd % 16)) % 16
  const newExtraData = newExtraSizesEnd + alignPad
  const deltaTail = newExtraData - extraData
  const shifted = [
    [16, strings + deltaRoot],
    [20, text + deltaRoot],
    [44, extraOffsets + deltaRoot],
    [48, extraSizes + deltaRoot],
    [52, newExtraData],
    [24, offsets + deltaTail],
    [28, sizes + deltaTail],
    [32, data + deltaTail],
  ] as const
  const outHeader = Buffer.from(bytes.subarray(0, 56))
  for (const [field, value] of shifted) {
    requirePsb(value >= 0 && value <= 0xffffffff, 'header offset')
    outHeader.writeUInt32LE(value, field)
  }
  outHeader.writeUInt32LE(headerChecksum(outHeader), 40)
  return Buffer.concat([
    outHeader,
    bytes.subarray(56, root),
    newRoot,
    middle,
    Buffer.alloc(alignPad),
    bytes.subarray(extraData),
  ])
}
