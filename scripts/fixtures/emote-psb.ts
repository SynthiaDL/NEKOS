// Synthetic Pure PSB v4. Keep this tiny writer independent of the import reader.
import assert from 'node:assert/strict'

function vector(items: number[]) {
  const result = Buffer.alloc(4 + 2 * items.length)
  result[0] = 0x0e
  result.writeUInt16LE(items.length, 1)
  result[3] = items.length ? 0x0e : 0x0c
  items.forEach((item, i) => result.writeUInt16LE(item, 4 + 2 * i))
  return result
}

// Each prefix reserves its own range of ASCII edges, including a zero terminator.
function names(keys: string[]) {
  const bases: number[] = [], parents: number[] = []
  let next = 1
  const ends = keys.map((key, id) => {
    let node = 0
    for (const byte of Buffer.from(key + '\0')) {
      assert(byte < 128)
      if (bases[node] === undefined) {
        bases[node] = next
        next += 128
      }
      const child = bases[node] + byte
      parents[child] = node
      node = child
    }
    bases[node] = id
    return node
  })
  return Buffer.concat([vector(bases), vector(parents), vector(ends)])
}

function offsets(buffers: Buffer[]) {
  let size = 0
  return vector(buffers.map(buffer => {
    const start = size
    size += buffer.length
    return start
  }))
}

function encode(metadata: Metadata, object?: Record<string, unknown>) {
  const keys: string[] = [], strings: Buffer[] = []
  const textures: Buffer[] = [Buffer.from([31, 0, 25]), Buffer.from([5, 31, 4])]
  function value(item: unknown): Buffer {
    if (item === null) return Buffer.of(0x01)
    if (typeof item === 'number') {
      if (item === 0) return Buffer.of(0x04)
      if (Number.isInteger(item)) {
        if (item >= -128 && item < 128) return Buffer.of(0x05, item)
        const bytes = Buffer.of(0x06, 0, 0)
        bytes.writeInt16LE(item, 1)
        return bytes
      }
      const bytes = Buffer.alloc(9)
      bytes[0] = 0x1f
      bytes.writeDoubleLE(item, 1)
      return bytes
    }
    if (typeof item === 'string') {
      const bytes = Buffer.of(0x16, 0, 0)
      bytes.writeUInt16LE(strings.push(Buffer.from(item + '\0')) - 1, 1)
      return bytes
    }
    if (Buffer.isBuffer(item)) return Buffer.of(0x19, textures.indexOf(item))
    if (Array.isArray(item)) {
      const children = item.map(value)
      return Buffer.concat([Buffer.of(0x20), offsets(children), ...children])
    }
    assert(item && typeof item === 'object')
    const fields = Object.entries(item).map(([name, field]) => ({
      id: keys.includes(name) ? keys.indexOf(name) : keys.push(name) - 1,
      field,
    })).sort((a, b) => a.id - b.id)
    // A dictionary may refer to a child more than once.
    const starts = new Map<unknown, number>()
    const children: Buffer[] = []
    let size = 0
    const references = fields.map(({field}) => {
      if (!starts.has(field)) {
        starts.set(field, size)
        const child = value(field)
        children.push(child)
        size += child.length
      }
      return starts.get(field)!
    })
    return Buffer.concat([Buffer.of(0x21), vector(fields.map(({id}) => id)), vector(references), ...children])
  }
  const root = value(object ? { metadata, object, textures } : { metadata, textures })
  const header = Buffer.alloc(56)
  header.write('PSB\0')
  header.writeUInt32LE(4, 4)
  header.writeUInt32LE(header.length, 8)
  const sections: Buffer[] = [header]
  let position = header.length
  function section(field: number, ...buffers: Buffer[]) {
    header.writeUInt32LE(position, field)
    for (const buffer of buffers) {
      sections.push(buffer)
      position += buffer.length
    }
  }
  section(12, names(keys))
  section(36, root)
  section(16, offsets(strings))
  section(20, ...strings)
  section(44, vector([]))
  section(48, vector([]))
  section(52)
  section(24, offsets(textures))
  section(28, vector(textures.map(data => data.length)))
  section(32, ...textures)
  // Header Adler-32 covers both offset blocks, excluding the checksum itself.
  let a = 1, b = 0
  for (const byte of Buffer.concat([header.subarray(8, 40), header.subarray(44)])) {
    a = (a + byte) % 65521
    b = (a + b) % 65521
  }
  header.writeUInt32LE(a + b * 65536, 40)
  return Buffer.concat(sections)
}

const labels = [
  'head_UD', 'head_LR', 'head_slant', 'body_UD', 'body_LR', 'face_eye_UD', 'face_eye_LR',
  'face_hitomi_sp', 'face_eye_open', 'face_eye_sp', 'face_eyebrow', 'face_eyebrow_sp',
  'face_mouth', 'face_mouth_sp', 'face_eye_hi', 'face_tears', 'face_cheek', 'face_talk',
]

function timeline(label: string, end: number) {
  return {
    label, diff: 0, lastTime: -1, loopBegin: -1, loopEnd: -1,
    variableList: labels.map((label, i) => ({
      label,
      frameList: label === 'face_talk' ? [] : [
        { time: 0, type: 2, content: { easing: 0, value: i === 0 ? 31 : i / 2 } },
        { time: end, type: 0, content: null },
      ],
    })),
  }
}

type Metadata = { variableList: { label: string }[], timelineControl: ReturnType<typeof timeline>[] }

export function syntheticPsb(
  tracks: readonly string[], waiting: string, endTime = 31, edit?: (metadata: Metadata) => void,
) {
  const metadata = {
    variableList: [...labels, 'face_eyebrow'].map(label => ({label})),
    timelineControl: [
      ...tracks.map(label => timeline(label, endTime)),
      timeline('other', 31),
      {...timeline(waiting, 181), diff: 1, loopBegin: 0, loopEnd: 181},
    ],
  }
  edit?.(metadata)
  return encode(metadata)
}

export type EarFrameSpec = { time: number, bp: number[], cc?: unknown }
export type EarObjectSpec = {
  L: EarFrameSpec[]
  R: EarFrameSpec[]
  metaL?: string
  metaR?: string
}

export function earGrid(seed: number, integerZeros = false) {
  return Array.from({length: 32}, (_, i) => (integerZeros && i < 24 ? 0 : seed + i * 0.0125))
}

export function syntheticEarPsb(
  tracks: readonly string[],
  waiting: string,
  ears: EarObjectSpec,
  endTime = 31,
  editObject?: (object: Record<string, unknown>) => void,
) {
  const metadata = {
    variableList: [...labels, 'face_eyebrow'].map(label => ({label})),
    timelineControl: [
      ...tracks.map(label => timeline(label, endTime)),
      timeline('other', 31),
      {...timeline(waiting, 181), diff: 1, loopBegin: 0, loopEnd: 181},
    ],
  }
  const makeSide = (side: 'L' | 'R', frames: EarFrameSpec[], meta?: string) => ({
    label: side === 'L' ? '追加パーツ眉変形同期_le9' : '追加パーツ眉変形同期_le10',
    metadata: meta ?? `E-mote追加パーツ,追加_耳${side},10,76`,
    children: [{
      label: 'head_LR',
      children: [{
        label: 'face_eyebrow',
        frameList: frames.map(f => ({
          time: f.time,
          content: { mesh: { bp: f.bp, cc: f.cc === undefined ? null : f.cc } },
        })),
      }],
    }],
  })
  const untouchedShared = { tag: 'interned-sibling', values: [1, 2, 3] }
  const object: Record<string, unknown> = {
    head_parts: {
      motion: {
        base: {
          layer: [{
            label: 'root_layer',
            children: [
              { label: 'keep_a', ref: untouchedShared },
              { label: 'keep_b', ref: untouchedShared },
              makeSide('L', ears.L, ears.metaL),
              makeSide('R', ears.R, ears.metaR),
            ],
          }],
        },
      },
    },
  }
  editObject?.(object)
  return encode(metadata, object)
}
