import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import { setup, approve, receipt } from './test-fixtures/workflow.ts'
import { runArtPipeline } from './pipeline/run.ts'
import { fileAt } from './pipeline/flow.ts'
import { files, sameFile, writeJsonAtomic } from './shared/files.ts'

test('定稿后续跑只核验原交付，不能追加探索、返修、调用预算或导入回执', async (t) => {
  const { options, actorDir, log } = setup(t)
  const done = await approve({ ...options, repairs: { exploration: 1 }, maxCalls: 5 })
  assert('status' in done && done.status === 'ready' && done.explorationStop)
  const resume = { ...options, resume: true }
  const feedbackPath = receipt(options, 'repair', undefined, [{ cell: 'stand_blue', goal: 'fix', allowed: [] }])
  const snapshot = () => files(actorDir).map((name) => [name, fs.readFileSync(path.join(actorDir, name))])
  const before = snapshot()
  const checkpointTime = fs.statSync(fileAt(actorDir), { bigint: true }).mtimeNs
  for (const extra of [
    { repairs: { exploration: 2 } },
    { repairs: { design: 1 } },
    { maxCalls: 60 },
    { maxCalls: 60, dryRun: true },
    { feedbackPath },
  ]) {
    await assert.rejects(runArtPipeline({ ...resume, ...extra }), /已定稿.*新建任务/)
  }
  const cli = spawnSync(process.execPath, [
    path.join(import.meta.dirname, 'run-pipeline.ts'), '--actor-dir', actorDir, '--resume', '--max-calls', '60',
  ], { encoding: 'utf8', windowsHide: true, env: { ...process.env, CODEX_BIN: path.join(actorDir, 'missing') } })
  assert.notEqual(cli.status, 0)
  assert.match(cli.stderr, /已定稿.*新建任务/)
  assert.equal(cli.stdout, '')
  assert.deepEqual(await runArtPipeline(resume), done)
  const preview = await runArtPipeline({ ...resume, dryRun: true })
  assert('dryRun' in preview && preview.used === done.totalModelCalls)
  assert.equal(log.length, done.totalModelCalls)
  assert.equal(fs.statSync(fileAt(actorDir), { bigint: true }).mtimeNs, checkpointTime)
  assert.deepEqual(snapshot(), before)
})

test('定稿时仍有落选稿待修，追加返修次数也不能启动新批次', async (t) => {
  const { options, request, designSpecPath, clearDefects, log } = setup(t, 'micro')
  request.candidateCount = 2
  request.behaviors[0].candidates.push({ png: 'b.png', camera: 'thigh' })
  writeJsonAtomic(designSpecPath, request)
  const run = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const result = await run(job)
    if (job.roleName === 'micro_inspect') clearDefects()
    return result
  }
  const done = await approve(options)
  assert('status' in done && done.status === 'ready')
  assert.deepEqual(done.batches[0].pending, ['initial-1'])
  assert.equal(done.review?.decision?.candidate, 'initial-2')
  const resume = { ...options, resume: true }
  await assert.rejects(runArtPipeline({ ...resume, repairs: { design: 1 } }), /已定稿.*新建任务/)
  assert.deepEqual(await runArtPipeline(resume), done)
  assert.equal(log.length, done.totalModelCalls)
})

test('启用探索时，预演即拒绝目标格数超过派工上限的委托', async (t) => {
  const { options, request, designSpecPath, actorDir, log } = setup(t)
  request.matrix.poses.push({ id: 'wave', label: 'wave', brief: 'greet', coverage: { blue: 'required' } })
  request.behaviors.push({ ...request.behaviors[0], id: 'wave', cells: ['wave_blue'], candidates: [] })
  request.explorations.push({ cell: 'wave_blue', goal: 'expressive wave', allowed: [] })
  request.maxJobs = 1
  writeJsonAtomic(designSpecPath, request)
  const plan = await runArtPipeline({ ...options, dryRun: true })
  assert('dryRun' in plan && plan.cells.length === 2)
  for (const dryRun of [true, false]) {
    await assert.rejects(runArtPipeline({ ...options, dryRun, repairs: { exploration: 1 } }), /探索目标格数超过派工上限/)
  }
  assert(!fs.existsSync(actorDir))
  assert.deepEqual(log, [])
})

test('只交付人选的合格整套，原画、镜头、行为、注册与签收可脱离任务目录查看', async (t) => {
  const { options, request, designSpecPath, actorDir, base } = setup(t)
  request.candidateCount = 2
  request.behaviors[0].candidates.push({ png: 'b.png', camera: 'thigh' })
  writeJsonAtomic(designSpecPath, request)
  const waiting = await runArtPipeline(options)
  assert('status' in waiting && waiting.status === 'awaiting_review' && waiting.review)
  assert(!fs.existsSync(path.join(actorDir, 'delivery')))
  const other = waiting.review.candidates.find(id => id !== waiting.review!.recommended)!
  const feedbackPath = receipt(options, 'approve', other)
  const result = await runArtPipeline({ ...options, resume: true, feedbackPath })
  assert('status' in result && result.status === 'ready' && result.deliveryPath && result.designPath)
  const dir = result.deliveryPath
  const json = (name: string) => JSON.parse(fs.readFileSync(path.join(dir, name), 'utf8'))
  const manifest = json('design.json')
  assert.deepEqual(manifest.approval, JSON.parse(fs.readFileSync(feedbackPath, 'utf8')))
  assert.equal(manifest.acceptance.confirmedDefects, 0)
  assert.equal(manifest.acceptance.result, 'PASS')
  assert.deepEqual(manifest.matrix, request.matrix)
  assert.deepEqual(manifest.lines, request.lines)
  assert.deepEqual(manifest.cells, [{ id: 'stand_blue', original: 'originals/stand_blue.png' }])
  const input = request.behaviors[0].candidates[waiting.review.candidates.indexOf(other)]
  assert(sameFile(path.join(dir, manifest.cells[0].original), path.join(base, input.png)))
  assert.equal(json('choices.json')[0].camera, input.camera)
  assert.equal(json('behaviors.json')[0].intent, request.behaviors[0].intent)
  assert.equal(json('registration.json')[0].cell, 'stand_blue')
  assert(!fs.existsSync(path.join(dir, 'authors')))
  for (const name of files(dir)) {
    if (name !== 'design.json') assert(sameFile(path.join(dir, name), path.join(result.designPath, name)))
    if (name.endsWith('.json')) assert(!fs.readFileSync(path.join(dir, name), 'utf8').includes(JSON.stringify(base).slice(1,-1)))
  }
})

test('返修交付时配对真实母版，交付副本或路径变化均拒绝续跑', async (t) => {
  const { options, clearDefects, log, actorDir } = setup(t, 'micro')
  const first = await runArtPipeline(options)
  assert('status' in first && first.status === 'escalated')
  clearDefects()
  const resume = { ...options, resume: true, repairs: { design: 1 } }
  const result = await approve(resume)
  assert('status' in result && result.status === 'ready' && result.deliveryPath && result.designPath)
  const dir = result.deliveryPath
  const record = JSON.parse(fs.readFileSync(path.join(dir, 'design.json'), 'utf8'))
  assert.equal(record.cells[0].master, 'authors/stand_blue.xcf')
  const calls = log.length
  for (const file of ['design.json', record.cells[0].master, record.cells[0].original, 'views/stand_blue/0.png']) {
    const copy = path.join(dir, file)
    const saved = fs.readFileSync(copy)
    fs.appendFileSync(copy, '!')
    await assert.rejects(runArtPipeline(resume), /交付包已变化/)
    fs.writeFileSync(copy, saved)
  }
  const checkpoint = fileAt(actorDir)
  writeJsonAtomic(checkpoint, { ...result, deliveryPath: result.designPath })
  await assert.rejects(runArtPipeline(resume), /交付目录不匹配/)
  writeJsonAtomic(checkpoint, result)
  fs.renameSync(dir, path.join(actorDir, 'relocated'))
  await assert.rejects(runArtPipeline(resume), /交付包缺失/)
  assert.equal(log.length, calls)
})

test('交付原图在写好清单后核验一次，发布后独立复验一次', async (t) => {
  const { options } = setup(t)
  const waiting = await runArtPipeline(options)
  assert('status' in waiting && waiting.review)
  const reads: string[] = []
  const open = fs.openSync
  t.mock.method(fs, 'openSync', (file: fs.PathLike, flags: fs.OpenMode, mode?: fs.Mode) => {
    if (flags === 'r' && typeof file === 'string' && file.includes(path.sep + 'delivery' + path.sep)
        && file.endsWith(path.join('originals', 'stand_blue.png'))) {
      const dir = path.dirname(path.dirname(file))
      assert(fs.existsSync(path.join(dir, 'design.json')))
      reads.push(path.basename(dir))
    }
    return open(file, flags, mode)
  })
  const done = await runArtPipeline({ ...options, resume: true, feedbackPath: receipt(options) })
  assert('status' in done && done.status === 'ready')
  assert.equal(reads.length, 2)
  assert.match(reads[0], /^\.preparing-/)
  assert.equal(reads[1], waiting.review.ticket)
})

test('复制期间来源增项、临时目录被改写或发布时损坏均不能登记交付成功', async (t) => {
  for (const phase of ['source', 'stage', 'published']) {
    const { options, actorDir, read } = setup(t)
    const waiting = await runArtPipeline(options)
    assert('status' in waiting && waiting.review)
    const dest = path.join(actorDir, 'delivery', waiting.review.ticket)
    const original = path.join('originals', 'stand_blue.png')
    const copy = fs.copyFileSync
    const rename = fs.renameSync
    const copying = t.mock.method(fs, 'copyFileSync', (from: fs.PathLike, to: fs.PathLike, mode?: number) => {
      copy(from, to, mode)
      if (!String(to).includes('.preparing-') || !String(to).endsWith(original)) return
      if (phase === 'source') fs.writeFileSync(path.join(path.dirname(String(from)), 'extra.png'), 'extra')
      if (phase === 'stage') fs.appendFileSync(to, '!')
    })
    const publishing = t.mock.method(fs, 'renameSync', (from: fs.PathLike, to: fs.PathLike) => {
      rename(from, to)
      if (phase === 'published' && to === dest) fs.appendFileSync(path.join(dest, original), '!')
    })
    try {
      await assert.rejects(
        runArtPipeline({ ...options, resume: true, feedbackPath: receipt(options) }),
        phase === 'source' ? /交付来源已变化/ : /交付包已变化/,
      )
    } finally {
      copying.mock.restore()
      publishing.mock.restore()
    }
    assert.equal(fs.existsSync(dest), phase === 'published')
    const checkpoint = read('art-state.json')
    assert.equal(checkpoint.review.decision.action, 'approve')
    assert.equal(checkpoint.deliveryPath, undefined)
    assert.notEqual(checkpoint.status, 'ready')
  }
})

test('发布后写断点中断，续跑恢复同一份签收，绝不覆盖内容不符的交付包', async (t) => {
  const { options, actorDir, log, read } = setup(t)
  const waiting = await runArtPipeline(options)
  assert('status' in waiting && waiting.review)
  const feedbackPath = receipt(options)
  const resume = { ...options, resume: true }
  const calls = log.length
  const rename = fs.renameSync
  const fail = t.mock.method(fs, 'renameSync', (from: fs.PathLike, to: fs.PathLike) => {
    if (to === fileAt(actorDir) && JSON.parse(fs.readFileSync(from, 'utf8')).status === 'ready')
      throw new Error('interrupt after publish')
    rename(from, to)
  })
  try {
    await assert.rejects(runArtPipeline({ ...resume, feedbackPath }), /interrupt after publish/)
  } finally {
    fail.mock.restore()
  }
  const checkpoint = read('art-state.json')
  assert.equal(checkpoint.review.decision.action, 'approve')
  assert.equal(checkpoint.deliveryPath, undefined)
  await assert.rejects(runArtPipeline({ ...resume, repairs: { exploration: 1 } }), /已定稿.*新建任务/)
  assert.deepEqual(read('art-state.json'), checkpoint)
  const dir = path.join(actorDir, 'delivery', waiting.review.ticket)
  const unexpected = path.join(dir, 'unrelated.txt')
  fs.writeFileSync(unexpected, 'keep')
  await assert.rejects(runArtPipeline(resume), /交付包已变化/)
  assert.equal(fs.readFileSync(unexpected, 'utf8'), 'keep')
  fs.unlinkSync(unexpected)
  const recovered = await runArtPipeline(resume)
  assert('status' in recovered && recovered.status === 'ready' && recovered.deliveryPath === dir)
  assert.equal(log.length, calls)
})
