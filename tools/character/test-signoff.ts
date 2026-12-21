import { setup, receipt } from './test-fixtures/workflow.ts'
import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { withBrowser } from '../../scripts/browser.ts'
import { sameFile, writeJsonAtomic } from './shared/files.ts'
import { runArtPipeline } from './pipeline/run.ts'
import { readState } from './pipeline/flow.ts'
import { verifyReview } from './pipeline/signoff.ts'
import { loadDesign } from './design/brief.ts'

test('定稿前不交付，人工可改选整套，拒绝跨任务、过期和被改写的回执', async (t) => {
  const { options, log, request, designSpecPath, read } = setup(t)
  request.candidateCount = 2
  request.behaviors[0].candidates.push({ png: 'b.png', camera: 'thigh' })
  writeJsonAtomic(designSpecPath, request)
  const a = await runArtPipeline(options)
  assert('status' in a && a.status === 'awaiting_review' && a.review)
  assert.equal(a.designPath, undefined)
  assert.equal(a.deliveryPath, undefined)
  assert.deepEqual(a.review.candidates, ['initial-1', 'initial-2'])
  const n = log.length
  const again = { ...options, resume: true }
  const b = await runArtPipeline(again)
  assert('status' in b && b.review?.ticket === a.review.ticket)
  const alternate = a.review.candidates.find((id) => id !== a.review!.recommended)!
  const feedbackPath = receipt(options, 'approve', alternate)
  const input = { ...again, feedbackPath }
  const original = read(path.basename(feedbackPath))
  for (const change of [
    { ticket: 'elsewhere' },
    { candidate: 'unknown' },
    { edits: [{}] },
    { action: 'repair' },
    { unknown: 1 },
  ]) {
    writeJsonAtomic(feedbackPath, { ...original, ...change })
    await assert.rejects(runArtPipeline(input), /人工|批准/)
  }
  writeJsonAtomic(feedbackPath, original)
  const c = await runArtPipeline(input)
  assert('status' in c && c.status === 'ready' && c.review && c.designPath && c.deliveryPath)
  assert.equal(path.basename(path.dirname(c.designPath)), alternate)
  const { evidence } = readState(options.actorDir)
  const verified = verifyReview(options.actorDir, c.batches, c.review, Object.freeze(evidence), loadDesign(designSpecPath))
  assert.equal(verified.approved, alternate)
  assert.equal(verified.winner, a.review.recommended)
  assert.equal(evidence.winner, a.review.recommended)
  assert.equal(log.length, n)
  await assert.rejects(runArtPipeline(input), /已定稿.*新建任务/)
  const d = await runArtPipeline(again)
  assert('status' in d && d.status === 'ready')
  assert.equal(d.designPath, c.designPath)
  assert.equal(d.deliveryPath, c.deliveryPath)
  assert.equal(d.review?.decision?.candidate, alternate)
  assert.equal(log.length, n)
  writeJsonAtomic(path.join(path.dirname(a.review.page), 'decision.json'), {
    ...original,
    candidate: a.review.recommended,
  })
  await assert.rejects(runArtPipeline(again), /定稿记录/)
})
test('定稿后用人工改选稿另建任务，独立初审与计数，取消恢复后仍须重新签收', async (t) => {
  const { options, request, designSpecPath, log } = setup(t)
  request.candidateCount = 2
  request.behaviors[0].candidates.push({ png: 'b.png', camera: 'thigh' })
  writeJsonAtomic(designSpecPath, request)
  const first = await runArtPipeline(options)
  assert('status' in first && first.review)
  const alternate = first.review.candidates.find((id) => id !== first.review!.recommended)
  assert(alternate)
  const feedbackPath = receipt(options, 'approve', alternate)
  const resume = { ...options, resume: true }
  const signed = await runArtPipeline({ ...resume, feedbackPath })
  assert('status' in signed && signed.status === 'ready' && signed.deliveryPath)
  const original = path.join(signed.deliveryPath, 'originals', 'stand_blue.png')
  const next = setup(t)
  fs.copyFileSync(original, path.join(next.base, 'selected.png'))
  next.request.behaviors[0].candidates = [{ png: 'selected.png', camera: 'thigh' }]
  writeJsonAtomic(next.designSpecPath, next.request)
  const waiting = await runArtPipeline(next.options)
  assert('status' in waiting && waiting.status === 'awaiting_review' && waiting.review)
  assert.equal(waiting.totalModelCalls, 5)
  assert.equal(waiting.batches[0].versions[0].parent, null)
  assert.notEqual(waiting.review.ticket, first.review.ticket)
  const nextResume = { ...next.options, resume: true }
  await assert.rejects(runArtPipeline({ ...nextResume, feedbackPath }), /过期/)
  const controller = new AbortController()
  const run = next.options.deps!.roleRunner!
  let attempts = 0
  next.options.deps!.roleRunner = async (job) => {
    const result = await run(job)
    if (job.roleName === 'production_plan') {
      assert(sameFile(original, job.attachImages![0]), '派工原画与人工改选稿不符')
      if (++attempts === 1) {
        controller.abort(new Error('用户取消'))
        job.signal!.throwIfAborted()
      }
    }
    return result
  }
  const cancelled = await runArtPipeline({ ...nextResume, repairs: { exploration: 2 }, signal: controller.signal })
  assert('status' in cancelled && cancelled.status === 'cancelled')
  assert.equal(cancelled.review, undefined)
  assert.equal(cancelled.deliveryPath, undefined)
  const revised = await runArtPipeline(nextResume)
  assert('status' in revised && revised.status === 'awaiting_review' && revised.review)
  assert.equal(attempts, 2)
  assert.equal(revised.batches.length, 2, '没有胜过新任务首稿时应停止探索')
  assert.equal(revised.batches[1].versions[0].parent, 'initial-1')
  assert.equal(revised.review.recommended, 'initial-1')
  assert.equal(revised.deliveryPath, undefined)
  assert.equal(revised.totalModelCalls, next.log.length)
  const second = await runArtPipeline({ ...nextResume, feedbackPath: receipt(next.options, 'approve', 'explore-1-1') })
  assert('status' in second && second.status === 'ready' && second.deliveryPath)
  assert(!sameFile(original, path.join(second.deliveryPath, 'originals', 'stand_blue.png')))
  assert.deepEqual(await runArtPipeline(resume), signed)
  assert.equal(log.length, signed.totalModelCalls)
})
test('人工反馈按格限区，只返修一次，预算耗尽后原目标续跑，评审隔离，旧回执失效', async (t) => {
  const { options, log } = setup(t)
  const initial = await runArtPipeline(options)
  assert('status' in initial && initial.review)
  const again = { ...options, resume: true }
  const patch = { left: 10, top: 10, width: 55, height: 101 }
  const edit = { cell: 'stand_blue', goal: 'soften cuffs · 私人要求', allowed: [patch] }
  for (const invalid of [
    [edit, edit],
    [{ ...edit, goal: ' ' }],
    [{ ...edit, cell: 'no' }],
    [{ ...edit, allowed: [{ ...patch, width: 80 }] }],
  ]) {
    await assert.rejects(
      runArtPipeline({ ...again, feedbackPath: receipt(options, 'repair', undefined, invalid) }),
      /重复|非空|反馈|范围/,
    )
  }
  const feedbackPath = receipt(options, 'repair', undefined, [edit])
  const wait = await runArtPipeline({ ...again, feedbackPath })
  assert('status' in wait && wait.status === 'budget')
  assert(!log.includes('production_plan'))
  await assert.rejects(runArtPipeline({ ...again, feedbackPath }), /一次/)
  const run = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    if (['production_plan', 'design_producer', 'micro_compare'].includes(job.roleName))
      assert.match(job.prompt!, /私人要求/)
    else assert.doesNotMatch(job.prompt!, /私人要求/)
    const value = await run(job)
    if (job.roleName === 'production_plan') {
      const r = JSON.parse(value.response)
      Object.assign(r.jobs[0], { scope: 'local', regions: [patch] })
      return { response: JSON.stringify(r) }
    }
    return value
  }
  const next = { ...again, repairs: { design: 3 } }
  const pause = await runArtPipeline({ ...next, maxCalls: 6 })
  assert('status' in pause && pause.status === 'budget')
  const revised = await runArtPipeline({ ...next, maxCalls: 60 })
  assert('status' in revised && revised.status === 'awaiting_review' && revised.review)
  assert.equal(log.filter((k) => k === 'production_plan').length, 1)
  assert(log.includes('micro_compare'))
  assert.equal(revised.batches.length, 2)
  assert.deepEqual(revised.review.candidates, ['initial-1', 'repair-1-1'])
  assert.notEqual(initial.review.ticket, revised.review.ticket)
  assert.equal(revised.designPath, undefined)
  assert.equal(revised.deliveryPath, undefined)
  await assert.rejects(runArtPipeline({ ...next, feedbackPath }), /过期/)
  const final = await runArtPipeline({ ...next, feedbackPath: receipt(options, 'approve', 'repair-1-1') })
  assert('status' in final && final.status === 'ready' && final.designPath?.includes('repair-1-1'))
  assert(final.deliveryPath && fs.statSync(final.deliveryPath).isDirectory())
})
test('人工返修破坏保护区时只保留旧稿，回到人工确认', async (t) => {
  const { options } = setup(t)
  await runArtPipeline(options)
  const patch = { left: 20, top: 20, width: 10, height: 10 }
  const run = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const value = await run(job)
    if (job.roleName !== 'production_plan') return value
    const r = JSON.parse(value.response)
    Object.assign(r.jobs[0], { scope: 'local', regions: [patch] })
    return { response: JSON.stringify(r) }
  }
  const f = receipt(options, 'repair', undefined, [{ cell: 'stand_blue', goal: 'soften cuffs', allowed: [patch] }])
  const result = await runArtPipeline({ ...options, resume: true, feedbackPath: f, repairs: { design: 3 } })
  assert('status' in result && result.status === 'awaiting_review' && result.review)
  assert.deepEqual(result.review.candidates, ['initial-1'])
  assert.equal(result.batches.length, 2)
  assert.match(result.batches[1].versions[0].reason, /保护区/)
  await assert.rejects(
    runArtPipeline({ ...options, resume: true, feedbackPath: receipt(options, 'approve', 'repair-1-1') }),
    /不合格/,
  )
  fs.appendFileSync(result.review.page, 'changed')
  await assert.rejects(runArtPipeline({ ...options, resume: true }), /页面/)
})
test('人工定稿页跨格切换不串意见，选区换算到原画，手机和桌面均可导出', async (t) => {
  const { options, request, designSpecPath, log } = setup(t)
  request.matrix.poses.push({ id: 'wave', label: 'wave', brief: 'greet', coverage: { blue: 'required' } })
  request.behaviors.push({
    ...request.behaviors[0],
    id: 'wave',
    cells: ['wave_blue'],
    candidates: [{ png: 'b.png', camera: 'thigh' }],
  })
  writeJsonAtomic(designSpecPath, request)
  const run = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    if (job.roleName === 'micro_cross') {
      log.push(job.roleName)
      return {
        response: JSON.stringify({
          summary: 'set',
          checked: ['stand_blue', 'wave_blue'],
          completed: true,
          findings: [],
          preferences: [],
        }),
      }
    }
    const r = await run(job)
    if (
      ['micro_identity', 'micro_inspect', 'micro_game'].includes(job.roleName) &&
      job.prompt!.includes('wave_blue')
    ) {
      return { response: JSON.stringify({ ...JSON.parse(r.response), checked: ['wave_blue'] }) }
    }
    return r
  }
  const waiting = await runArtPipeline(options)
  assert('status' in waiting && waiting.status === 'awaiting_review' && waiting.review)
  const review = waiting.review
  assert.deepEqual(review.candidates, ['initial-1'])
  await withBrowser(async ({ page, setViewport, errors }) => {
    await page.goto(pathToFileURL(review.page).href)
    await page.locator('body[data-ready=yes]').waitFor()
    const save = page.locator('#save')
    const goal = page.locator('#goal')
    const boxes = page.locator('#boxes span')
    const art = page.locator('#art')
    const downloads: string[] = []
    page.on('download', (file) => downloads.push(file.suggestedFilename()))
    async function submit() {
      await page.locator('#agree').check()
      const [file] = await Promise.all([page.waitForEvent('download'), save.click()])
      return JSON.parse(fs.readFileSync(await file.path(), 'utf8'))
    }
    await save.click()
    assert.match(await page.locator('#msg').innerText(), /勾选/)
    assert.deepEqual(downloads, [])
    assert.deepEqual(await submit(), {
      ticket: review.ticket,
      candidate: 'initial-1',
      action: 'approve',
      edits: [],
    })
    await page.locator('#draw').click()
    await art.evaluate((image: HTMLImageElement) => image.decode())
    const pt = await art.boundingBox()
    assert(pt)
    await page.mouse.move(pt.x + 45, pt.y + 80)
    await page.mouse.down()
    await page.mouse.move(pt.x + 10, pt.y + 20)
    await page.mouse.up()
    assert.equal(await boxes.count(), 1)
    await save.click()
    assert.match(await page.locator('#msg').innerText(), /填写/)
    await goal.fill('修改衣角')
    await page.locator('#cell').selectOption({ index: 1 })
    assert.equal(await goal.inputValue(), '')
    assert.equal(await boxes.count(), 0)
    await page.locator('#cell').selectOption({ index: 0 })
    assert.equal(await goal.inputValue(), '修改衣角')
    for (const [width, height] of [
      [390, 844],
      [320, 560],
      [844, 390],
    ]) {
      await setViewport(width, height, { mobile: true })
      await art.evaluate((image: HTMLImageElement) => image.decode())
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
    }
    assert.deepEqual(await submit(), {
      ticket: review.ticket,
      candidate: 'initial-1',
      action: 'repair',
      edits: [{ cell: 'stand_blue', goal: '修改衣角', allowed: [{ left: 10, top: 20, width: 35, height: 60 }] }],
    })
    assert.deepEqual(downloads, Array(2).fill('design-' + review.ticket + '.json'))
    await page.locator('#undo').click()
    assert.equal(await boxes.count(), 0)
    assert.deepEqual(errors, { consoleErrors: [], pageErrors: [] })
  })
  const f = receipt(options, 'repair', undefined, [
    { cell: 'stand_blue', goal: 'soften cuffs · 本格意见', allowed: [] },
  ])
  const production = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    if (['production_plan', 'design_producer', 'micro_compare'].includes(job.roleName)) {
      assert.match(job.prompt!, /本格意见/)
      assert.doesNotMatch(job.prompt!, /wave_blue/)
    } else assert.doesNotMatch(job.prompt!, /本格意见/)
    return production(job)
  }
  const result = await runArtPipeline({ ...options, resume: true, feedbackPath: f, repairs: { design: 1 } })
  assert('status' in result && result.status === 'awaiting_review' && result.review)
  assert.equal(log.filter((r) => r === 'micro_compare').length, 1)
  assert.equal(log.filter((r) => r === 'design_producer').length, 1)
  assert.equal(log.filter((r) => r === 'micro_cross').length, 2)
  const next = result.review.page
  await withBrowser(async ({ page, errors }) => {
    await page.goto(pathToFileURL(next).href)
    await page.locator('body[data-ready=yes]').waitFor()
    assert.match(await page.locator('#result').innerText(), /本格意见/)
    await page.locator('#sets button:last-child').click()
    await page.locator('#art').evaluate((image: HTMLImageElement) => image.decode())
    assert.match(await page.locator('#art').getAttribute('src') ?? '', /repair-1-1/)
    assert.equal(await page.locator('#goal').inputValue(), '')
    assert.deepEqual(errors, { consoleErrors: [], pageErrors: [] })
  })
  const file = (i: number, id: string) =>
    path.join(
      options.actorDir,
      'design',
      result.batches[i].name,
      result.batches[i].folder,
      'evidence',
      id,
      'out',
      'originals',
      'wave_blue.png',
    )
  assert.deepEqual(fs.readFileSync(file(0, 'initial-1')), fs.readFileSync(file(1, 'repair-1-1')))
})

test('写入回执后断点保存中断，只能用原决定完成导入，成功后不可重放', async (t) => {
  const { options, actorDir, log } = setup(t)
  const a = await runArtPipeline(options)
  assert('status' in a && a.review)
  const count = log.length
  const feedbackPath = receipt(options)
  const submit = { ...options, resume: true, feedbackPath }
  const dest = path.join(actorDir, 'art-state.json')
  const move = fs.renameSync
  const hook = t.mock.method(fs, 'renameSync', (src: fs.PathLike, target: fs.PathLike) => {
    if (target === dest) throw new Error('interrupted')
    move(src, target)
  })
  try {
    await assert.rejects(runArtPipeline(submit), /interrupted/)
  } finally {
    hook.mock.restore()
  }
  const wrong = path.join(actorDir, 'wrong.json')
  writeJsonAtomic(wrong, {
    candidate: a.review.recommended,
    ticket: a.review.ticket,
    action: 'repair',
    edits: [{ cell: 'stand_blue', goal: 'different', allowed: [] }],
  })
  await assert.rejects(runArtPipeline({ ...submit, feedbackPath: wrong }), /已登记/)
  const restored = await runArtPipeline(submit)
  assert('status' in restored && restored.status === 'ready' && restored.designPath)
  await assert.rejects(runArtPipeline(submit), /已定稿.*新建任务/)
  assert.equal(log.length, count)
})
