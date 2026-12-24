import test, { type TestContext } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { withBrowser } from '../../scripts/browser.ts'
import { runIsolated } from './agent/request.ts'
import { resolveSafeRelativePath } from './contracts/manifest-boundary.ts'
import { runProcess } from './shared/process.ts'
import { makeRectPng } from './test-fixtures/png.ts'
import { roleFixture } from './test-fixtures/roles.ts'

function fixture(t: TestContext) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'board-runtime-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 }))
  return dir
}

test('预览素材路径须在委托目录内，扩展名、文件存在性和目录链接均须核验', (t) => {
  const dir = fixture(t)
  const root = path.join(dir, 'brief')
  const other = path.join(dir, 'other')
  fs.mkdirSync(root)
  fs.mkdirSync(other)
  const image = makeRectPng(16, 16, [2, 2, 14, 14]).buf
  fs.writeFileSync(path.join(other, 'outside.png'), image)
  fs.writeFileSync(path.join(root, 'ref.png'), image)
  const resolve = (name: string) => resolveSafeRelativePath(root, name, '参考图', { allowedExtensions: ['.png'] })
  assert.equal(resolve('ref.png').absolute, path.join(root, 'ref.png'))
  assert.throws(() => resolve('../other/outside.png'), /越界路径段/)
  assert.throws(() => resolve(path.join(other, 'outside.png')), /相对 POSIX 路径/)
  assert.throws(() => resolve('ref.jpg'), /扩展名/)
  assert.throws(() => resolve('missing.png'), /文件不存在/)
  fs.symlinkSync(other, path.join(root, 'link'), process.platform === 'win32' ? 'junction' : 'dir')
  assert.throws(() => resolve('link/outside.png'), /真实路径逃逸/)
})

test('工作台子进程启动错误不重复关闭描述符，超时和取消均收回进程', async (t) => {
  const dir = fixture(t)
  const options = {
    cwd: dir,
    eventsFile: path.join(dir, 'events.jsonl'),
    stderrFile: path.join(dir, 'stderr.log'),
    command: process.execPath,
    args: ['-e', 'setTimeout(()=>{},30000)'],
    stdinText: 'test',
    timeoutSec: 1,
  }
  await assert.rejects(runProcess({ ...options, command: path.join(dir, 'missing-program') }), { code: 'ENOENT' })
  const cancel = new AbortController()
  const pending = runProcess({ ...options, signal: cancel.signal })
  cancel.abort()
  await assert.rejects(pending, /已取消/)
  await assert.rejects(runProcess(options), /子进程超时/)
  assert.equal((await runProcess({ ...options, args: ['-e', 'process.exit(0)'], timeoutSec: 10 })).code, 0)
})

test('取消浏览器操作会关闭会话，浏览器提前退出时在途操作失败', { timeout: 60_000 }, async () => {
  await assert.rejects(withBrowser(async () => assert.fail('已取消任务不得启动'), { signal: AbortSignal.abort() }),
    { name: 'AbortError' })
  const cancel = new AbortController()
  let disconnected = false
  await assert.rejects(withBrowser(async ({ page }) => {
    page.context().browser()!.once('disconnected', () => { disconnected = true })
    const pending = page.evaluate(() => new Promise<void>(() => {}))
    cancel.abort()
    return pending
  }, { signal: cancel.signal }), { name: 'AbortError' })
  assert(disconnected)
  let started = false
  await assert.rejects(withBrowser(async ({ page, cdp }) => {
    started = true
    await cdp.send('Browser.close')
    await page.evaluate(() => new Promise<void>(() => {}))
  }), /closed|destroyed|disconnected/i)
  assert(started)
})

test('隔离副本被改写时拒绝回执，销毁工作目录且不改变原件', async (t) => {
  const root = fixture(t)
  const image = path.join(root, 'private-name.png')
  fs.writeFileSync(image, 'original')
  const { spec } = roleFixture(root, 'board_reply').load()
  let folder = ''
  let calls = 0
  await assert.rejects(runIsolated(async ({ cwd, attachImages }) => {
    folder = cwd
    assert.deepEqual(fs.readdirSync(cwd), ['sample-1.png'])
    fs.writeFileSync(attachImages![0], 'modified')
    return { response: '{}' }
  }, {
    roleName: 'board_reply', roleSpec: spec, prompt: 'test',
    logDir: root, attachImages: [image],
  }, () => calls++), /任务输入发生变化/)
  assert.equal(calls, 1)
  assert(!fs.existsSync(folder))
  assert.equal(fs.readFileSync(image, 'utf8'), 'original')
})

test('输入副本或调用登记失败时不得启动执行器', async t => {
  const root = fixture(t)
  const { spec } = roleFixture(root, 'board_reply').load()
  const image = path.join(root, 'source.png')
  const job = { roleName: 'board_reply' as const, roleSpec: spec, logDir: root, prompt: 'test', attachImages: [image] }
  const run = async () => assert.fail('材料或登记无效时不得派发')
  await assert.rejects(runIsolated(run, job, () => assert.fail('复制失败不得登记')), { code: 'ENOENT' })
  fs.writeFileSync(image, 'first')
  await assert.rejects(runIsolated(run, job, () => { throw Error('save failed') }), /save failed/)
})
