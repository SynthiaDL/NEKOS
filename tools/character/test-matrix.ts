import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { actorSpec } from './contracts/spec.ts'
import { inspectionGroups } from './design/inspection.ts'
import { microInputs } from './design/registration.ts'
import { writeJsonAtomic } from './shared/files.ts'
import { matrixFixture } from './test-fixtures/matrix.ts'
import { makeRectPng } from './test-fixtures/png.ts'

test('矩阵轴、禁用项、可选组合和标准姿势均为强约束', () => {
  const data = matrixFixture()
  assert.deepEqual(actorSpec(data).cells.map((c) => c.id), ['stand_blue', 'wave_blue'])
  data.optional = ['stand_red']
  assert.deepEqual(actorSpec(data).cells.map((c) => c.id), ['stand_blue', 'wave_blue', 'stand_red'])
  assert.throws(() => actorSpec({ ...data, primary: 'stand_red' }), /须为必需项/)
  assert.throws(() => actorSpec({ ...data, reference: 'stand_blue' }), /矩阵字段/)
  for (const id of ['wave_red', 'stand_blue', 'unknown'])
    assert.throws(() => actorSpec({ ...data, optional: [id] }), /未授权/)
  assert.throws(() => actorSpec({ ...data, optional: ['stand_red', 'stand_red'] }), /重复/)
  assert.throws(() => actorSpec({ ...data, expressions: [] }), /表情/)
  assert(Reflect.deleteProperty(data.poses[0].coverage, 'red'))
  assert.throws(() => actorSpec(data), /字段/)
})

test('跨格审校分组兼顾同装不同姿势和同姿势不同装，排除未选格和重复参照', () => {
  const data = matrixFixture()
  assert.deepEqual(inspectionGroups(actorSpec(data)), [
    [
      { id: 'stand_blue', pose: 'neutral', outfit: 'shirt' },
      { id: 'wave_blue', pose: 'raised', outfit: 'shirt' },
    ],
  ])
  for (const pose of data.poses) pose.coverage.red = 'required'
  const groups = inspectionGroups(actorSpec(data))
  assert.deepEqual(groups.map((group) => group.map((c) => c.id)), [
    ['stand_blue', 'wave_blue'],
    ['stand_blue', 'stand_red', 'wave_red'],
    ['wave_blue', 'wave_red'],
  ])
})

test('跨格审校分批保留全套和各衣装的参照，同一姿势跨批也有共同参照', () => {
  const outfits = ['blue', 'red', 'gold', 'green', 'silver', 'white'].map((id) => ({ id, label: id, brief: id }))
  const coverage = Object.fromEntries(outfits.map(({ id }) => [id, 'required']))
  const poses = ['stand', 'wave', 'sit', 'kneel', 'bow', 'turn'].map((id) => ({ id, label: id, brief: id, coverage }))
  const matrix = actorSpec({ ...matrixFixture(), poses, outfits })
  const groups = inspectionGroups(matrix).map((group) => group.map((c) => c.id))
  for (const group of groups) {
    assert(group.length <= 6)
    assert.equal(new Set(group).size, group.length)
  }
  for (const { id, pose, outfit } of matrix.cells) {
    assert(groups.some((g) => g.includes(id) && g.includes(matrix.primary) && g.includes('stand_' + outfit.id)))
    assert(groups.some((g) => g.includes(id) && g.includes(pose.id + '_blue')))
  }
})

test('实际角色规格完整覆盖两轴，原画目录能排除禁用组合', () => {
  const spec = actorSpec(JSON.parse(fs.readFileSync(path.join(import.meta.dirname, 'specs/nagi.json'), 'utf8')))
  assert.equal(spec.cells.filter((c) => c.kind === 'required').length, 11)
  assert.equal(spec.cells.filter((c) => c.kind === 'optional').length, 7)
  assert.equal(spec.all.filter((c) => !c.selected).length, 3)
  assert.equal(spec.primary, 'rest_day')
  const groups = inspectionGroups(spec)
  for (const c of spec.cells) {
    const variants = spec.cells.filter((other) => other.pose.id === c.pose.id)
    assert(groups.some((g) => variants.every((p) => g.some((s) => s.id === p.id))))
    assert(groups.some((g) => g.some((s) => s.id === c.id) && g.some((s) => s.id === 'rest_' + c.outfit.id)))
  }
})

test('精修逐格核对原稿与注册位置，作者母版可选，拒绝缺格、重号、越权或漂移', (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'art-registration-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const matrix = actorSpec(matrixFixture())
  const png = (id: string) => path.join(root, 'originals', id + '.png')
  const xcf = path.join(root, 'authors', 'wave_blue.xcf')
  fs.mkdirSync(path.join(root, 'originals'))
  fs.mkdirSync(path.join(root, 'authors'))
  fs.writeFileSync(xcf, 'gimp xcf fixture')
  for (const { id } of matrix.cells)
    fs.writeFileSync(png(id), makeRectPng(80, 120, [15, 10, 65, 110]).buf)
  const [first, second] = matrix.cells.map(({ id }) => ({
    cell: id,
    transform: { left: 0, top: 0, ...matrix.canvas },
    metrics: {},
  }))
  const load = (rows: unknown[]) => {
    writeJsonAtomic(path.join(root, 'registration.json'), rows)
    return microInputs(root, matrix)
  }
  const art = load([second, first])
  assert.deepEqual(art.get(first.cell), { png: png(first.cell), xcf: undefined })
  assert.deepEqual(art.get(second.cell), { png: png(second.cell), xcf })
  assert.throws(() => load([first]), /注册记录不完整/)
  assert.throws(() => load([first, first]), /注册格重复/)
  assert.throws(() => load([first, { ...second, cell: 'wave_red' }]), /注册格重复或无效/)
  second.transform.height -= 2
  assert.throws(() => load([first, second]), /投影不符 wave_blue/)
  second.transform.height += 2
  fs.writeFileSync(xcf, 'invalid')
  assert.throws(() => load([first, second]), /wave_blue 精修母版无效/)
})
