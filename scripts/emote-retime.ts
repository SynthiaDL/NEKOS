import { psbFields, psbList, psbNumeric, readPsb, type Value } from './emote-psb.ts'

// The end marker is one frame past the transition (30 -> 24 intervals).
const originalEnd = 31
const runtimeEnd = 25

// These are variable names in the reviewed two-keyframe format, independent
// of the set of expression timelines selected by the portrait manifest.
const active = new Set([
  'head_UD', 'head_LR', 'head_slant', 'body_UD', 'body_LR',
  'face_eye_UD', 'face_eye_LR', 'face_hitomi_sp', 'face_eye_open', 'face_eye_sp',
  'face_eyebrow', 'face_eyebrow_sp', 'face_mouth', 'face_mouth_sp',
  'face_eye_hi', 'face_tears', 'face_cheek',
])
// Older timelines omit this entire group of empty channels.
const extension = ['act_sp2', 'act_sp3', 'vr_LR', 'vr_UD']

function label(value: Value | undefined, path: string) {
  if (typeof value !== 'string' || !value) throw Error(path + ' 标签无效')
  return value
}

function integer(value: Value | undefined, expected: number, path: string) {
  const n = psbNumeric(value)
  if (!n?.integer || n.number !== expected) throw Error(`${path} 必须为整数 ${expected}，实际 ${n?.number ?? '无效'}`)
  return n
}

function markers(root: Value, tracks: readonly string[], waiting: string, time: number) {
  const metadata = psbFields(psbFields(root, 'root').get('metadata'), 'metadata')
  // Several parts can declare the same control (e.g. both eyes). A timeline,
  // in contrast, must have a single frame list per control.
  const variables = new Set(psbList(metadata.get('variableList'), 'metadata.variableList').map(v =>
    label(psbFields(v, 'metadata.variableList').get('label'), 'metadata.variableList')))
  const required = new Set([...variables, ...active])
  for (const key of extension) required.delete(key)
  const targets = new Set([...tracks, waiting])
  if (!tracks.length || targets.size !== tracks.length + 1) throw Error('等待差分或表情主轨重复')
  const found = new Set<string>()
  const locations: number[] = []
  for (const item of psbList(metadata.get('timelineControl'), 'metadata.timelineControl')) {
    const track = psbFields(item, 'timelineControl')
    const name = label(track.get('label'), 'timelineControl')
    if (!targets.has(name)) continue
    if (found.has(name)) throw Error(name + ' 时间轴重复')
    found.add(name)
    if (name === waiting) {
      integer(track.get('diff'), 1, name + ' 等待差分 diff')
      integer(track.get('loopBegin'), 0, name + ' 等待循环 loopBegin')
      const end = psbNumeric(track.get('loopEnd'))
      if (!end?.integer || end.number <= 0) throw Error(name + ' 等待循环 loopEnd 无效')
      continue
    }
    integer(track.get('diff'), 0, name + ' 表情主轨 diff')
    for (const field of ['lastTime', 'loopBegin', 'loopEnd']) {
      integer(track.get(field), -1, name + ' 非循环主轨 ' + field)
    }
    const seen = new Set<string>()
    for (const entry of psbList(track.get('variableList'), name + ' variableList')) {
      const variable = psbFields(entry, name + ' variableList')
      const key = label(variable.get('label'), name + ' 变量')
      const path = name + ' ' + key
      if (seen.has(key)) throw Error(path + ' 变量重复')
      if (!variables.has(key)) throw Error(path + ' 未知变量')
      seen.add(key)
      const frames = psbList(variable.get('frameList'), path + ' frameList')
      if (!active.has(key)) {
        if (frames.length) throw Error(path + ' 应为空帧列表')
        continue
      }
      if (frames.length !== 2) throw Error(path + ' frameList 必须恰有两帧')
      const first = psbFields(frames[0], path + ' 首帧')
      integer(first.get('time'), 0, path + ' 首帧 time')
      integer(first.get('type'), 2, path + ' 首帧 type')
      const content = psbFields(first.get('content'), path + ' 首帧 content')
      if (!psbNumeric(content.get('value')) || !psbNumeric(content.get('easing'))) {
        throw Error(path + ' 首帧目标 value 或缓动 easing 无效')
      }
      const last = psbFields(frames[1], path + ' 末帧')
      integer(last.get('type'), 0, path + ' 末帧 type')
      if (last.get('content') !== null) throw Error(path + ' 末帧 content 必须为空')
      const {byte} = integer(last.get('time'), time, path + ' 末帧 time')
      if (byte === undefined) throw Error(path + ' 末帧 time 共享或编码宽度异常')
      locations.push(byte)
    }
    for (const key of required) if (!seen.has(key)) throw Error(name + ' 缺少变量 ' + key)
    if (extension.some(key => seen.has(key))) {
      for (const key of extension) if (!seen.has(key)) throw Error(name + ' 缺少变量 ' + key)
    }
  }
  for (const name of targets) if (!found.has(name)) throw Error('缺少时间轴 ' + name)
  return locations.sort((x, y) => x - y)
}

export function planExpressions(model: string, source: Buffer, tracks: readonly string[], waiting: string) {
  function inspect(bytes: Buffer, time: number) {
    try {
      const {root, chunks} = readPsb(bytes)
      return {locations: markers(root, tracks, waiting, time), chunks}
    } catch (error) {
      throw Error(`${model} 表情主轨检查失败 ${error instanceof Error ? error.message : error}`, {cause: error})
    }
  }
  const {locations, chunks} = inspect(source, originalEnd)
  return {
    changes: locations.length,
    build() {
      const copy = Buffer.from(source)
      for (const offset of locations) copy[offset] = runtimeEnd
      return copy
    },
    verify(output: Buffer) {
      if (output.length !== source.length) throw Error(model + ' PSB 长度变化')
      const after = inspect(output, runtimeEnd)
      if (after.chunks.length !== chunks.length ||
        chunks.some((chunk, i) => !chunk.equals(after.chunks[i]))) throw Error(model + ' PSB 贴图资源变化')
      // Equal-width edits allow a stronger check than comparing decompiled
      // values. Every byte between successive allowed edits must be identical.
      let start = 0
      if (locations.length !== after.locations.length) throw Error(model + ' 表情结束标记数量变化')
      for (const [i, offset] of locations.entries()) {
        if (after.locations[i] !== offset || !source.subarray(start, offset).equals(output.subarray(start, offset))) {
          throw Error(model + ' PSB 非目标数据变化')
        }
        start = offset + 1
      }
      if (!source.subarray(start).equals(output.subarray(start))) throw Error(model + ' PSB 非目标数据变化')
    },
  }
}
