import test, { type TestContext } from 'node:test'
import fs from 'node:fs'
import path from 'node:path'
import assert from 'node:assert/strict'
import os from 'node:os'
import { ColorType, PNG } from '@jimp/pngjs'
import { crc32 } from 'node:zlib'
import { decodePlan, runJobs, UnsafeCandidate, type Job, type PlanCell } from './design/jobs.ts'
import { decodePng, encodePng } from './image/png.ts'
import { fillSolidRgba } from './test-fixtures/png.ts'

const box = (left: number, width = 1) => ({ left, top: 0, width, height: 1 })
const cell: PlanCell = { id: 'one', width: 12, height: 8, allowed: [], roots: [] }
const task = (cell = 'one', left = 0): Job => ({
  cell,
  regions: [box(left)],
  roots: [],
  scope: 'local',
  goal: 'fix',
})
function plan(jobs: Job[], cells = [cell], max = 12) {
  const decoded = decodePlan({ completed: true, jobs }, cells, max)
  assert(decoded !== 'declined')
  return decoded
}

function fixture(t: TestContext) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'worker-jobs-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  const bytes = encodePng(cell.width, cell.height, fillSolidRgba(cell.width, cell.height, [1, 2, 3, 255]))
  const file = path.join(dir, 'parent.png')
  fs.writeFileSync(file, bytes)
  const sources = new Map([[cell.id, file]])
  const read = (f: string) => decodePng(fs.readFileSync(f))
  const edit = (f: string, n: number, color = [7, 8, 9, 255]) => {
    const img = read(f)
    img.rgba.set(color, 4 * n)
    const result = path.join(path.dirname(f), 'draw.png')
    fs.writeFileSync(result, encodePng(img.width, img.height, img.rgba))
    return result
  }
  return { dir, file, bytes, sources, read, edit }
}

test('生产规划按格绑定全部问题，不同格上的同一根因各有一次派工', () => {
  const x = { ...cell, roots: ['x', 'y'] }
  const y = { ...cell, id: 'two', roots: ['x'] }
  const a = { ...task(), roots: ['y', 'x'] }
  const b = { ...task('two'), roots: ['x'] }
  assert.deepEqual(plan([b, a], [x, y]), [b, a])
  assert.equal(plan([a], [x]).length, 1)
  assert.equal(plan([task()]).length, 1)
  assert.throws(() => plan([a, b], [x, y], 1), /预算/)
  assert.throws(() => plan([a], [x, y]), /遗漏生产格/)
  assert.throws(() => plan([a], [x, x]), /生产格/)
  assert.throws(() => plan([{ ...a, roots: ['x'] }], [x]), /遗漏生产根因/)
  assert.throws(() => plan([{ ...a, roots: ['x', 'y', 'x'] }], [x]), /重复编号.*根因/)
  assert.throws(() => plan([a], [cell]), /未知派工根因/)
  assert.throws(() => plan([task()], [x]), /遗漏生产根因/)
  assert.throws(() => plan([b]), /未知格/)
  assert.throws(() => plan([task('one ')]), /空格/)
  assert.throws(() => plan([{ ...a, roots: ['x', 'y '] }], [x]), /空格/)
})

test('只接受完整派工或明确拒绝，旧的任务编号和依赖字段均无效', () => {
  assert.equal(decodePlan({ completed: false, jobs: [] }, [cell], 1), 'declined')
  assert.throws(() => decodePlan({ completed: false, jobs: null }, [cell], 1), /任务数组/)
  assert.throws(() => decodePlan({ completed: false, jobs: [task()] }, [cell], 1), /未完成/)
  assert.throws(() => decodePlan({ completed: true, jobs: [] }, [cell], 1), /没有任务/)
  assert.throws(() => decodePlan({ completed: false, jobs: [], reason: 'extra' }, [cell], 1), /字段/)
  for (const extra of [{ id: 'one' }, { dependsOn: [] }, { dependsOn: ['another'] }, { filename: '../art' }]) {
    const obsolete = { ...task(), ...extra }
    assert.throws(() => plan([obsolete]), /字段/)
  }
})

test('局部授权按矩形并集校验，拒绝窄缝、越界和伪整稿', () => {
  const local = { ...task(), regions: [box(1, 4)] }
  const whole: Job = { ...task(), scope: 'whole', regions: [] }
  const limits = { ...cell, allowed: [box(1, 2), box(3, 2)] }
  assert.equal(plan([local], [limits]).length, 1)
  assert.equal(plan([whole]).length, 1)
  assert.throws(() => plan([whole], [limits]), /越权整稿/)
  assert.throws(() => plan([{ ...whole, regions: [box(2)] }]), /越权整稿/)
  assert.throws(() => plan([local], [{ ...limits, allowed: [box(1, 1), box(3, 2)] }]), /超出生产授权/)
  assert.throws(() => plan([{ ...local, regions: [] }]), /指定区域/)
  assert.throws(() => plan([{ ...local, regions: [{ ...box(0, 12), height: 8 }] }]), /保留/)
  assert.throws(() => plan([task('one', 12)]), /超出画布/)
  assert.throws(() => plan([task('one', 1.5)]), /非负整数/)
})

test('相交、不相交或按根因分拆的同格任务均在派发前拒绝，执行入口也不能绕过', async (t) => {
  const { dir, sources } = fixture(t)
  const never = async () => assert.fail('不能启动 Worker')
  const x = { ...cell, roots: ['x', 'y'] }
  for (const pair of [
    [task(), task()],
    [task(), task('one', 3)],
    [task(), { ...task(), scope: 'whole' as const, regions: [] }],
    [{ ...task(), roots: ['x'] }, { ...task('one', 3), roots: ['y'] }],
  ]) {
    assert.throws(() => plan(pair, [pair[0].roots.length ? x : cell]), /重复派工.*一个 Worker/)
    await assert.rejects(runJobs(pair, sources, dir, 2, never), /重复派工.*一个 Worker/)
  }
  const legacy = { ...task(), dependsOn: [] }
  await assert.rejects(runJobs([legacy], sources, dir, 1, never), /字段/)
  await assert.rejects(runJobs([], sources, dir, 1, never), /遗漏生产格/)
  sources.set('two', sources.get('one')!)
  await assert.rejects(runJobs([task()], sources, dir, 1, never), /遗漏生产格/)
  const disguised = { ...task('two'), regions: [{ ...box(0, cell.width), height: cell.height }] }
  await assert.rejects(runJobs([task(), disguised], sources, dir, 2, never), /保留未授权区域/)
  assert.deepEqual(fs.readdirSync(dir), ['parent.png'])
})

test('同格一个 Worker 覆盖多项根因与多块区域，保留真实像素变化数及区间内隐藏颜色', async (t) => {
  const { dir, file, bytes, sources, read, edit } = fixture(t)
  const roots = ['hand', 'tail']
  const regions = [box(1, 2), box(2), box(8)]
  const jobs = plan([{ ...task(), roots, regions }], [{ ...cell, roots, allowed: [box(1, 2), box(8)] }], 1)
  let calls = 0
  const outputs = await runJobs(jobs, sources, dir, 3, async (job, input) => {
    calls++
    assert.deepEqual(job, jobs[0])
    assert.notEqual(input, file)
    return edit(edit(input, 1, [9, 8, 7, 0]), 8, [5, 4, 3, 255])
  })
  assert.equal(calls, 1)
  assert.equal(outputs.size, 1)
  assert.deepEqual(fs.readFileSync(file), bytes)
  const selected = outputs.get('one')!
  const expected = decodePng(bytes).rgba
  expected.set([9, 8, 7, 0], 4)
  expected.set([5, 4, 3, 255], 32)
  assert.deepEqual(read(selected).rgba, expected)
  const evidence = path.join(path.dirname(selected), 'job.json')
  assert.deepEqual(JSON.parse(fs.readFileSync(evidence, 'utf8')), { job: jobs[0], changed: 2 })
  await assert.rejects(runJobs(jobs, sources, dir, 1, async (_, input) => edit(input, 4)), UnsafeCandidate)
})

test('跨格任务可并行，后交付的格不覆盖另一格，整稿和局部修改各自隔离', async (t) => {
  const { dir, file, bytes, sources, read, edit } = fixture(t)
  const jobs = plan([{ ...task(), scope: 'whole', regions: [] }, task('two', 2)], [cell, { ...cell, id: 'two' }])
  sources.set('two', file)
  let release!: () => void
  const wait = new Promise<void>((resolve) => { release = resolve })
  const events: string[] = []
  const outputs = await runJobs(jobs, sources, dir, 2, async (job, input) => {
    events.push('start-' + job.cell)
    assert.deepEqual(fs.readFileSync(input), bytes)
    if (job.cell === 'one') await wait
    else release()
    events.push('finish-' + job.cell)
    return edit(input, job.cell === 'one' ? 11 : 2)
  })
  assert.deepEqual(events, ['start-one', 'start-two', 'finish-two', 'finish-one'])
  assert.deepEqual([...outputs.keys()], ['one', 'two'])
  assert.equal(read(outputs.get('one')!).rgba[44], 7)
  assert.equal(read(outputs.get('one')!).rgba[8], 1)
  assert.equal(read(outputs.get('two')!).rgba[8], 7)
  assert.equal(read(outputs.get('two')!).rgba[44], 1)
  assert.deepEqual(fs.readFileSync(file), bytes)
})

test('像素改变时直接保留交稿 PNG 以匹配作者 XCF，只有编码改变时仍用原稿字节', async (t) => {
  const { dir, sources, edit, bytes } = fixture(t)
  const jobs = plan([task('one', 1)])
  for (const change of [true, false]) {
    let delivered!: Buffer
    const outputs = await runJobs(jobs, sources, dir, 1, async (_, input) => {
      const file = edit(input, 1, change ? [8, 9, 10, 255] : [1, 2, 3, 255])
      const png = fs.readFileSync(file)
      const block = Buffer.from('tEXtTitle\0retained')
      const len = Buffer.alloc(4), sum = Buffer.alloc(4)
      len.writeUInt32BE(block.length - 4)
      sum.writeUInt32BE(crc32(block))
      delivered = Buffer.concat([png.subarray(0, -12), len, block, sum, png.subarray(-12)])
      fs.writeFileSync(file, delivered)
      return file
    })
    assert.notDeepEqual(delivered, bytes)
    assert.deepEqual(fs.readFileSync(outputs.get('one')!), change ? delivered : bytes)
  }
})

test('拒收非 8 位交稿并在派工前排除非 8 位原稿', async (t) => {
  const { dir, sources, read } = fixture(t)
  const jobs = plan([task()])
  const { width, height } = cell
  const file = path.join(dir, 'high-depth.png')
  fs.writeFileSync(file, PNG.sync.write(
    { data: new Uint16Array(width * height * 4), width, height },
    { bitDepth: 16, colorType: ColorType.COLOR_ALPHA },
  ))
  assert.equal(read(file).bitDepth, 16)
  await assert.rejects(runJobs(jobs, sources, dir, 1, async () => file), /候选不是 8 位 PNG/)
  sources.set('one', file)
  await assert.rejects(runJobs(jobs, sources, dir, 1, async () => assert.fail('不该调用')), /工作副本须为 8 位 PNG/)
})

test('保护区一个隐藏 RGB 或透明度变化、尺寸漂移与改写输入均拒收', async (t) => {
  const { dir, file, sources, read, edit } = fixture(t)
  const jobs = plan([task()])
  edit(file, 2, [4, 5, 6, 0])
  sources.set('one', path.join(dir, 'draw.png'))
  await assert.rejects(
    runJobs(jobs, sources, dir, 1, async (_, i) => edit(i, 2, [5, 5, 6, 0])),
    UnsafeCandidate,
  )
  await assert.rejects(
    runJobs(jobs, sources, dir, 1, async (_, i) => edit(i, 2, [4, 5, 6, 1])),
    UnsafeCandidate,
  )
  await assert.rejects(
    runJobs(jobs, sources, dir, 1, async (_, i) => {
      const out = path.join(path.dirname(i), 'bad.png')
      fs.writeFileSync(out, encodePng(1, 1, new Uint8Array(4)))
      return out
    }),
    UnsafeCandidate,
  )
  await assert.rejects(
    runJobs(jobs, sources, dir, 1, async (_, i) => {
      fs.appendFileSync(i, ' ')
      return i
    }),
    /输入副本/,
  )
  assert.equal(read(sources.get('one')!).rgba[8], 4)
})
test('取消或失败后不再派发新工作，等待运行中的同伴并优先保留工具错误', async (t) => {
  const { dir, file, sources, edit } = fixture(t)
  const cells = ['a', 'b', 'c', 'd'].map((id) => ({ ...cell, id }))
  sources.clear()
  for (const { id } of cells) sources.set(id, file)
  const jobs = plan(cells.map(({ id }) => task(id)), cells)
  const calls: string[] = []
  await assert.rejects(
    runJobs(jobs, sources, dir, 2, async (j, i) => {
      calls.push(j.cell)
      if (j.cell === 'a') return edit(i, 2)
      await new Promise((resolve) => setImmediate(resolve))
      calls.push('finished')
      throw new Error('tool failed')
    }),
    /tool failed/,
  )
  assert.deepEqual(calls, ['a', 'b', 'finished'])
  const controller = new AbortController()
  await assert.rejects(
    runJobs(
      jobs,
      sources,
      dir,
      2,
      async (j, i) => {
        calls.push(j.cell)
        controller.abort(new Error('cancel'))
        return i
      },
      controller.signal,
    ),
    /cancel/,
  )
  assert.deepEqual(calls, ['a', 'b', 'finished', 'a'])
})
test('原稿或已校验交稿在本批其他格制作时发生变化，拒绝整批结果', async (t) => {
  const { dir, file, sources, edit } = fixture(t)
  sources.set('two', file)
  const jobs = plan([task(), task('two')], [cell, { ...cell, id: 'two' }])
  for (const original of [false, true]) {
    let snapshot = ''
    await assert.rejects(
      runJobs(jobs, sources, dir, 1, async (job, input) => {
        if (job.cell === 'one') snapshot = path.join(path.dirname(input), 'output.png')
        else fs.appendFileSync(original ? file : snapshot, ' ')
        return edit(input, 0)
      }),
      original ? /原稿发生变化/ : /已核验稿件发生变化/,
    )
  }
})

test('计划在使用前核验每格原稿，Worker 篡改任务副本不能转为整稿权限', async (t) => {
  const { dir, sources, edit } = fixture(t)
  const jobs = plan([task(), task('two')], [cell, { ...cell, id: 'two' }])
  await assert.rejects(
    runJobs(jobs, sources, dir, 2, async () => assert.fail('不该调用')),
    /缺少本格原稿/,
  )
  await assert.rejects(
    runJobs([jobs[0]], sources, dir, 1, async (j, input) => {
      j.scope = 'whole'
      j.regions = []
      return edit(input, 4)
    }),
    UnsafeCandidate,
  )
  assert.equal(jobs[0].scope, 'local')
  const preCancelled = new AbortController()
  preCancelled.abort(new Error('cancelled before registration'))
  await assert.rejects(
    runJobs([jobs[0]], sources, dir, 2, async () => assert.fail('不该调用'), preCancelled.signal),
    /cancelled before/,
  )
})
