import assert from 'node:assert/strict'
import { test } from 'node:test'
import { planExpressions } from './emote-retime.ts'
import { syntheticPsb } from './fixtures/emote-psb.ts'

const tracks = ['平常', '笑み']
const waiting = '待机'
const model = 'sample-maid-a'
const plan = (source: Buffer) => planExpressions(model, source, tracks, waiting)

test('按清单逐轨改写，保留同值目标、其他主轨、等待差分、空列表和两份资源', () => {
  const source = syntheticPsb(tracks, waiting)
  const expected = syntheticPsb(tracks, waiting, 25)
  for (let run = 0; run < 2; run++) {
    const job = planExpressions(model, source, tracks.toReversed(), waiting)
    assert.equal(job.changes, 34)
    const output = job.build()
    job.verify(output)
    assert.deepEqual(output, expected)
    assert.deepEqual(source, syntheticPsb(tracks, waiting))
  }
  assert.throws(() => plan(expected), /25/)
})

type Edit = NonNullable<Parameters<typeof syntheticPsb>[3]>
type Timeline = Parameters<Edit>[0]['timelineControl'][number]

test('扩展空通道可整组省略，出现时必须完整', () => {
  const extend: Edit = m => {
    for (const label of ['act_sp2', 'act_sp3', 'vr_LR', 'vr_UD']) {
      m.variableList.push({label})
      m.timelineControl[1].variableList.push({label, frameList: []})
    }
  }
  const job = plan(syntheticPsb(tracks, waiting, 31, extend))
  const copy = job.build()
  job.verify(copy)
  assert.deepEqual(copy, syntheticPsb(tracks, waiting, 25, extend))
  const partial = syntheticPsb(tracks, waiting, 31, m => {
    extend(m)
    m.timelineControl[1].variableList.pop()
  })
  assert.throws(() => plan(partial), /笑み.*vr_UD/)
})

test('精确核对主轨、等待差分、变量集合与关键帧，任一异常均在写副本前失败', () => {
  const cases: [string, Edit, RegExp][] = [
    ['缺少目标', m => m.timelineControl.splice(1, 1), /缺少时间轴 笑み/],
    ['同名差分', m => m.timelineControl.push({...m.timelineControl[1], diff: 1}), /笑み.*重复/],
    ['重复主轨', m => m.timelineControl.push(m.timelineControl[1]), /笑み.*重复/],
    ['缺少等待', m => m.timelineControl.pop(), /缺少时间轴 待机/],
    ['等待非差分', m => m.timelineControl.at(-1)!.diff = 0, /待机.*diff/],
    ['等待非循环', m => m.timelineControl.at(-1)!.loopEnd = -1, /待机.*loopEnd/],
    ['别处引用主轨列表', m => Object.assign(m, {alias: m.timelineControl}), /共享/],
  ]
  const badTrack: [string, (track: Timeline) => void, RegExp][] = [
    ['误选差分', t => t.diff = 1, /笑み.*diff/],
    ['循环起点', t => t.loopBegin = 0, /循环/],
    ['循环终点', t => t.loopEnd = 31, /循环/],
    ['重复变量', t => t.variableList.push(t.variableList[0]), /head_UD/],
    ['漏掉空变量', t => t.variableList.pop(), /face_talk/],
    ['未知变量', t => t.variableList[0].label = 'unknown', /unknown/],
    ['漏掉有效目标', t => t.variableList[0].frameList.length = 0, /head_UD/],
    ['空列表出现关键帧', t => t.variableList.at(-1)!.frameList = t.variableList[0].frameList, /face_talk/],
  ]
  for (const [name, change, reason] of badTrack) {
    cases.push([name, m => change(m.timelineControl[1]), reason])
  }
  const badFrames: [string, (frames: Timeline['variableList'][number]['frameList']) => void][] = [
    ['新增中间帧', f => f.splice(1, 0, {...f[0], time: 10})],
    ['缺少结束标记', f => f.pop()],
    ['首项时间', f => f[0].time = 1],
    ['首项类型', f => f[0].type = 1],
    ['首项内容为空', f => f[0].content = null],
    ['首项目标非有限数', f => f[0].content!.value = Number.NaN],
    ['缺少缓动', f => assert(Reflect.deleteProperty(f[0].content!, 'easing'))],
    ['混合时间', f => f[1].time = 25],
    ['末项类型', f => f[1].type = 2],
    ['末项内容非空', f => f[1].content = f[0].content],
    ['末项缺少空内容', f => assert(Reflect.deleteProperty(f[1], 'content'))],
  ]
  for (const [name, change] of badFrames) {
    cases.push([name, m => change(m.timelineControl[1].variableList[0].frameList), /笑み.*head_UD/])
  }
  for (const [name, edit, reason] of cases) {
    const source = syntheticPsb(tracks, waiting, 31, edit)
    const snapshot = Buffer.from(source)
    assert.throws(() => plan(source), (error: Error) =>
      error.message.includes(model) && reason.test(error.message), name)
    assert.deepEqual(source, snapshot, name)
  }
})

test('拒绝错误头部、重叠子项和被截断的资源', () => {
  const source = syntheticPsb(tracks, waiting)
  const broken = Buffer.from(source)
  broken.writeUInt32LE(0xffffffff, 36)
  assert.throws(() => plan(broken), /PSB.*header/)
  const shared = Buffer.from(source)
  // Root dictionary contains two keys followed by two 16-bit child offsets.
  const offsets = shared.readUInt32LE(36) + 1 + 8 + 4
  assert(shared.readUInt16LE(offsets + 2) > 0)
  shared.writeUInt16LE(0, offsets + 2)
  assert.throws(() => plan(shared), /PSB.*value/)
  assert.throws(() => plan(source.subarray(0, -1)), /PSB.*resource/)
})

test('回读对照独立原件，拒绝漏改、越界改动及资源变化', () => {
  const source = syntheticPsb(tracks, waiting)
  const job = plan(source)
  const output = job.build()
  const drift = syntheticPsb(tracks, waiting, 25, m => {
    m.timelineControl[2].variableList[0].frameList[1].time = 25
  })
  assert.throws(() => job.verify(source), /平常.*head_UD.*31/)
  assert.throws(() => job.verify(drift), /非目标数据变化/)
  assert.throws(() => job.verify(output.subarray(0, -1)), /长度变化/)
  output[output.length - 1] ^= 1
  assert.throws(() => job.verify(output), /贴图资源变化/)
})
