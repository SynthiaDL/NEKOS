import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import type { BatchRecord } from './pipeline/batches.ts'
import { fileAt } from './pipeline/flow.ts'
import { runArtPipeline } from './pipeline/run.ts'
import { files, sameTree, writeJsonAtomic } from './shared/files.ts'
import { setup, receipt } from './test-fixtures/workflow.ts'
import { actorUsage } from './usage.ts'

function archive(root: string, batch: BatchRecord) {
  const dir = path.join(root, 'design', batch.name)
  const work = path.join(dir, 'work')
  const evidence = path.join(dir, batch.folder, 'evidence', 'receipts')
  const sealed = path.join(dir, batch.folder, 'sealed', 'receipts')
  assert(sameTree(evidence, sealed))
  return { work, evidence, sealed }
}
const media = (dir: string) => files(dir).filter((f) => /\.(png|xcf)$/i.test(f))

test('未提交批次保留在途图片，提交后只回收媒体，后续返修和交付仍可追溯', async (t) => {
  const { options, actorDir, log, clearDefects, read } = setup(t, 'micro')
  const runner = options.deps!.roleRunner!
  options.deps!.roleRunner = async (job) => {
    const result = await runner(job)
    const name = job.roleName === 'design_producer' ? 'events.jsonl' : job.roleName + '.events.jsonl'
    fs.writeFileSync(path.join(job.logDir, name), JSON.stringify({
      type: 'turn.completed', usage: { input_tokens: 8, cached_input_tokens: 5, output_tokens: 4 },
    }) + '\n')
    return result
  }
  const partial = await runArtPipeline({ ...options, maxCalls: 3, concurrency: 1 })
  assert('status' in partial && partial.status === 'budget' && !partial.batches.length)
  const work = path.join(actorDir, 'design/initial/work')
  const inFlight = media(work)
  assert(inFlight.some((f) => f.endsWith('sample-1.png')))
  const resume = { ...options, resume: true, maxCalls: 60 }
  const preview = await runArtPipeline({ ...resume, dryRun: true })
  assert('dryRun' in preview && !preview.reclaimableMedia.paths.length)
  assert.deepEqual(media(work), inFlight)

  const first = await runArtPipeline(resume)
  assert('status' in first && first.status === 'escalated')
  assert.equal(first.totalModelCalls, 6)
  assert.deepEqual(media(work), [])
  const initial = archive(actorDir, first.batches[0])
  for (const f of inFlight) assert(fs.existsSync(path.join(initial.evidence, f)))
  clearDefects()
  const revised = await runArtPipeline({ ...resume, repairs: { design: 1 } })
  assert('status' in revised && revised.status === 'awaiting_review')
  const batch = revised.batches[1]
  const repair = archive(actorDir, batch)
  assert.deepEqual(media(repair.work), [])
  const master = media(repair.evidence).find((f) => f.endsWith('/master.xcf'))
  assert(master)
  assert(files(repair.work).some((f) => f.endsWith('/paint.json')))
  const requirements = read(`design/${batch.name}/${batch.folder}/evidence/repair-1-1/requirements.json`)
  assert.deepEqual(Object.keys(requirements).sort(), ['open', 'preserve'])
  assert.equal(requirements.open[0].checks.length, 2)
  const usage = await actorUsage(actorDir)
  assert.equal(usage.observed.logs, log.length)
  assert.equal(usage.checkpointMinusLogs, 0)
  const ready = await runArtPipeline({ ...resume, feedbackPath: receipt(options) })
  assert('status' in ready && ready.status === 'ready' && ready.deliveryPath)
  assert.deepEqual(fs.readFileSync(path.join(ready.deliveryPath, 'authors/stand_blue.xcf')),
    fs.readFileSync(path.join(repair.evidence, master)))
  assert.deepEqual(await actorUsage(actorDir), usage)
  fs.appendFileSync(path.join(repair.sealed, master), '!')
  await assert.rejects(runArtPipeline(resume), /快照/)
  assert.equal(log.length, revised.totalModelCalls)
})

test('写入批次断点失败时两份副本也不足以回收，续跑重用已付费回执', async (t) => {
  const { options, actorDir, log, read } = setup(t)
  const rename = fs.renameSync
  const hook = t.mock.method(fs, 'renameSync', (from: fs.PathLike, to: fs.PathLike) => {
    if (to === fileAt(actorDir) && JSON.parse(fs.readFileSync(from, 'utf8')).batches.length)
      throw Error('commit interrupted')
    rename(from, to)
  })
  await assert.rejects(runArtPipeline(options), /commit interrupted/)
  hook.mock.restore()
  assert.deepEqual(read('art-state.json').batches, [])
  const work = path.join(actorDir, 'design/initial/work')
  assert(media(work).length)
  const done = await runArtPipeline({ ...options, resume: true })
  assert('status' in done && done.status === 'awaiting_review')
  assert.equal(log.length, 5)
  assert.deepEqual(media(work), [])
})

test('断点提交后快照若被改写，本轮必须拒收并保留全部工作图片', async (t) => {
  const { options, actorDir } = setup(t)
  const rename = fs.renameSync
  let original: string[] = []
  const work = path.join(actorDir, 'design/initial/work')
  t.mock.method(fs, 'renameSync', (from: fs.PathLike, to: fs.PathLike) => {
    rename(from, to)
    if (to !== fileAt(actorDir) || original.length) return
    const [batch] = JSON.parse(fs.readFileSync(to, 'utf8')).batches
    if (batch) {
      original = media(work)
      const { sealed } = archive(actorDir, batch)
      fs.appendFileSync(path.join(sealed, original[0]), '!')
    }
  })
  await assert.rejects(runArtPipeline(options), /快照/)
  assert(original.length)
  assert.deepEqual(media(work), original)
})

test('文件占用允许部分回收，预演不写盘，续跑只补回收仍一致的副本', async (t) => {
  const { options, actorDir, log } = setup(t)
  const work = path.join(actorDir, 'design/initial/work')
  const unlink = fs.unlinkSync
  const blocked: string[] = []
  const hook = t.mock.method(fs, 'unlinkSync', (file: fs.PathLike) => {
    if (String(file).startsWith(work + path.sep) && String(file).endsWith('.png') && blocked.length < 3) {
      blocked.push(String(file))
      throw Object.assign(new Error('busy'), { code: 'EBUSY' })
    }
    unlink(file)
  })
  const a = await runArtPipeline(options)
  hook.mock.restore()
  assert('status' in a && a.status === 'awaiting_review')
  assert.equal(blocked.length, 3)
  const [ok, changed, linked] = blocked
  const bytes = fs.readFileSync(changed)
  bytes[0] ^= 1
  fs.writeFileSync(changed, bytes)
  fs.linkSync(linked, path.join(work, 'another.png'))
  const custom = path.join(work, 'custom.xcf')
  fs.writeFileSync(custom, 'custom')
  const snapshot = () => files(actorDir).map((name) => [name, fs.readFileSync(path.join(actorDir, name))])
  const before = snapshot()
  const resume = { ...options, resume: true }
  const preview = await runArtPipeline({ ...resume, dryRun: true })
  assert('dryRun' in preview)
  assert.deepEqual(preview.reclaimableMedia.paths, [path.relative(actorDir, ok).split(path.sep).join('/')])
  assert.equal(preview.reclaimableMedia.bytes, fs.statSync(ok).size)
  assert.deepEqual(snapshot(), before)
  await runArtPipeline(resume)
  assert(!fs.existsSync(ok))
  assert.deepEqual(fs.readFileSync(changed), bytes)
  assert(fs.existsSync(linked))
  assert.equal(fs.readFileSync(custom, 'utf8'), 'custom')
  const third = await runArtPipeline({ ...resume, dryRun: true })
  assert('dryRun' in third && !third.reclaimableMedia.paths.length)
  assert.equal(log.length, a.totalModelCalls)
})

test('工作区被替换为目录链接时不触碰指向的同名同内容文件', async (t) => {
  const { options, base, actorDir } = setup(t)
  const flow = await runArtPipeline(options)
  assert('status' in flow && flow.status === 'awaiting_review')
  const { work, evidence } = archive(actorDir, flow.batches[0])
  const outside = path.join(base, 'unrelated')
  fs.cpSync(evidence, outside, { recursive: true })
  const original = media(outside)
  assert(original.length)
  fs.renameSync(work, path.join(base, 'saved-work'))
  fs.symlinkSync(outside, work, process.platform === 'win32' ? 'junction' : 'dir')
  await runArtPipeline({ ...options, resume: true })
  assert.deepEqual(media(outside), original)
})

test('已提交的匿名对照页仍可按原相对路径查看所有图片', async (t) => {
  const { options, request, designSpecPath, actorDir } = setup(t)
  request.candidateCount = 2
  request.behaviors[0].candidates.push({ png: 'b.png', camera: 'thigh' })
  writeJsonAtomic(designSpecPath, request)
  const a = await runArtPipeline(options)
  assert('status' in a && a.status === 'awaiting_review')
  const { work, evidence } = archive(actorDir, a.batches[0])
  const page = 'choices/initial-2/compare.html'
  const html = fs.readFileSync(path.join(work, page), 'utf8')
  const images = media(evidence).filter((f) => f.startsWith('choices/initial-2/images/'))
  assert.equal(images.length, 12)
  assert.deepEqual(media(work), images)
  for (const image of images) assert(html.includes(image.slice('choices/initial-2/'.length)))
})
