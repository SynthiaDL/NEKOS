import assert from 'node:assert/strict'
import { gzipSync } from 'node:zlib'
import test, { type TestContext } from 'node:test'
import manifestFixture from '../tests/fixtures/config/assets/characters/v1-internal/manifest.json' with { type: 'json' }
import { readPortraitManifest } from './adv-portraits.ts'
import { installPortraits } from '../src/cli/repl/web/frontend/adv/portraits.ts'
import { liftHeight } from '../src/cli/repl/web/frontend/adv/lift.ts'
import { isLift } from '../src/cli/repl/web/frontend/adv/idle-format.ts'
import { createIdleSession, readFrame, type DeviceFactory, type IdleFrame } from '../src/cli/repl/web/frontend/adv/idle.ts'
import { createDevice, prepareDriver, type BodyPose, type Device } from '../src/cli/repl/web/frontend/adv/emote.ts'

const { portraits: layoutFixture, binding: layoutBinding } = readPortraitManifest(manifestFixture)

const base = 'http://localhost:3000/'
const lift = manifestFixture.expressionTracks.lifts[0].motion
const noLift = {startLift: () => false, stopLift() {}, lifting: false}
const validFrame: IdleFrame = {
  eyeX: 600,
  eyeY: 716,
  scale: 1.33,
  timelines: { lift, main: '平常', waiting: '差分用_waiting_loop' },
  expressions: {neutral: '平常', smile: 'joy', surprise: 'surprised', sad: 'down'},
  eyes: { ...layoutBinding!.eyes.chocola }
}

function frameFor(actorId: string): IdleFrame {
  return {
    ...validFrame,
    eyes: Object.hasOwn(layoutBinding!.eyes, actorId) ? { ...layoutBinding!.eyes[actorId] } : {}
  }
}

function actorIdFromUrl(url: string): string {
  const match = /\/api\/adv\/idle\/v1\/([a-z]+)\.psb/.exec(url)
  return match ? match[1] : 'chocola'
}

installPortraits(layoutFixture)

function validPsb(): Uint8Array {
  const bytes = new Uint8Array(64)
  bytes[0] = 80 // P
  bytes[1] = 83 // S
  bytes[2] = 66 // B
  bytes[3] = 0
  return bytes
}

function psbResponse(frame: IdleFrame = validFrame) {
  const header = JSON.stringify(frame).replace(/[^\x20-\x7e]/g, ch =>
    '\\u' + ch.charCodeAt(0).toString(16).padStart(4, '0'))
  return new Response(new Uint8Array(validPsb()), {
    status: 200,
    headers: { 'x-nekos-idle-frame': header }
  })
}

class FakeElement {
  tag: string
  className = ''
  hidden = false
  src = ''
  offsetWidth = 600
  parentElement: FakeElement | null = null
  children: FakeElement[] = []
  style: Record<string, string> & {
    setProperty(name: string, value: string): void
    removeProperty(name: string): void
  }

  constructor(tag: string) {
    this.tag = tag
    const props = new Map<string, string>()
    this.style = Object.assign(
      { visibility: '', maskImage: '', aspectRatio: '' } as Record<string, string>,
      {
        setProperty(name: string, value: string) { props.set(name, value) },
        removeProperty(name: string) { props.delete(name) }
      }
    )
  }

  get firstElementChild(): FakeElement | null {
    return this.children[0] ?? null
  }

  append(...nodes: FakeElement[]) {
    for (const node of nodes) {
      node.remove()
      node.parentElement = this
      this.children.push(node)
    }
  }

  remove() {
    if (!this.parentElement) return
    this.parentElement.children = this.parentElement.children.filter(child => child !== this)
    this.parentElement = null
  }
}

function setupEnv(t: TestContext) {
  let nextId = 1
  const queue = new Map<number, FrameRequestCallback>()
  let scheduled = 0
  const doc = {
    baseURI: base,
    hidden: false,
    createElement(tag: string) {
      return new FakeElement(tag)
    }
  }
  const globals: Record<string, unknown> = {
    document: doc,
    devicePixelRatio: 1,
    requestAnimationFrame(cb: FrameRequestCallback) {
      scheduled++
      const id = nextId++
      queue.set(id, cb)
      return id
    },
    cancelAnimationFrame(id: number) {
      queue.delete(id)
    }
  }
  for (const [name, value] of Object.entries(globals)) {
    const prior = Object.getOwnPropertyDescriptor(globalThis, name)
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true })
    t.after(() => {
      if (prior) Object.defineProperty(globalThis, name, prior)
      else Reflect.deleteProperty(globalThis, name)
    })
  }

  const art = new FakeElement('div')
  art.offsetWidth = 1280

  function makeImage(id: string, path = '/api/adv/actors/v1/' + id + '.png') {
    const img = new FakeElement('img')
    img.src = new URL(path, base).href
    img.className = 'adv-actor'
    return img
  }

  function tick(now: number) {
    const entries = [...queue.entries()]
    queue.clear()
    for (const [, cb] of entries) cb(now)
  }

  return {
    doc,
    art,
    artEl: art as unknown as HTMLElement,
    queue,
    scheduled: () => scheduled,
    tick,
    makeImage
  }
}

async function flushAsync() {
  for (let i = 0; i < 6; i++) await new Promise(resolve => setImmediate(resolve))
}

function psbResponseFor(urlOrActor: string) {
  return psbResponse(frameFor(urlOrActor.includes('/') ? actorIdFromUrl(urlOrActor) : urlOrActor))
}

test('微跳按绝对帧插值，丢帧不补播、超过终点归零，拒绝混合和多峰曲线', () => {
  const curve = {heightsMilli: [0, 500, 2000, 750, 0, 0]}
  const packet = (motion: unknown) => JSON.stringify({
    ...validFrame, timelines: {...validFrame.timelines, lift: motion}
  })
  assert.deepEqual(readFrame(packet(curve), 'chocola').timelines.lift, curve)
  assert.deepEqual([-1, Number.NaN, 0, .5, 1.5, 2, 3.75, 4, 5, 100].map(f => liftHeight(curve, f)),
    [0, 0, 0, .25, 1.25, 2, .1875, 0, 0, 0])
  assert.equal(liftHeight(lift, Number.NaN), 0)
  assert.equal(isLift({heightsMilli: [0, Symbol(), 0]}), false)
  for (const heightsMilli of [[0, 0], [1, 5, 0], [0, 3, 1], [0, 0, 0], [0, -1, 0],
    [0, 2.5, 0], [0, 30001, 0], [0, 3, 3, 0], [0, 2, 1, 3, 0], [0, 1, 0, 2, 0],
    [0, 1, ...Array(255).fill(0)]]) {
    assert.throws(() => readFrame(packet({heightsMilli}), 'chocola'), /微跳映射无效/)
  }
  assert.throws(() => readFrame(packet({...curve, ...lift}), 'chocola'), /微跳映射无效/)
})

test('readFrame 校验命名 JSON 字段范围与时间轴名称，拒绝旧数组和非法控制字符', () => {
  const asciiHeader = psbResponse().headers.get('x-nekos-idle-frame')
  assert.deepEqual(readFrame(asciiHeader, 'chocola'), validFrame)
  assert.deepEqual(readFrame(JSON.stringify(frameFor('vanilla')), 'vanilla'), frameFor('vanilla'))
  assert.deepEqual(readFrame(JSON.stringify(frameFor('azuki')), 'azuki'), frameFor('azuki'))

  const edge: IdleFrame = {
    eyeX: 1200,
    eyeY: 1800,
    scale: 20,
    timelines: { lift, main: 'a'.repeat(128), waiting: 'b' },
    expressions: {...validFrame.expressions, neutral: 'a'.repeat(128)},
    eyes: validFrame.eyes
  }
  assert.deepEqual(readFrame(JSON.stringify(edge), 'chocola'), edge)
  const extended = {...validFrame, timelines: {lift, main: '𠮷'.repeat(128), waiting: 'loop'},
    expressions: {...validFrame.expressions, neutral: '𠮷'.repeat(128)}}
  assert.deepEqual(readFrame(JSON.stringify(extended), 'chocola'), extended)
  assert.deepEqual(
    readFrame(JSON.stringify({ ...validFrame, scale: 0.01 }), 'chocola'),
    { ...validFrame, scale: 0.01 }
  )
  const serialized = JSON.stringify(validFrame)
  const exactBudget = ' '.repeat(8192 - Buffer.byteLength(serialized, 'utf8')) + serialized
  assert.equal(Buffer.byteLength(exactBudget, 'utf8'), 8192)
  assert.deepEqual(readFrame(exactBudget, 'chocola'), validFrame)
  const multiByteOver = JSON.stringify({ ...validFrame, pad: '汉'.repeat(3000) })
  assert(multiByteOver.length < 8192 && Buffer.byteLength(multiByteOver, 'utf8') > 8192)
  assert.throws(() => readFrame(multiByteOver, 'chocola'), TypeError)
  assert.throws(() => readFrame(JSON.stringify(validFrame), 'unknown'), TypeError)
  assert.throws(() => readFrame(JSON.stringify(validFrame), 'vanilla'), TypeError)
  assert.throws(() => readFrame(JSON.stringify(validFrame), 'azuki'), TypeError)

  const invalidHeaders: (string | null)[] = [
    null,
    '',
    '{bad-json',
    'null',
    '123',
    '"frame"',
    JSON.stringify([600, 716, 1.33]),
    JSON.stringify({ ...validFrame, eyeX: 0 }),
    JSON.stringify({ ...validFrame, eyeX: -5 }),
    JSON.stringify({ ...validFrame, eyeX: 1200.1 }),
    JSON.stringify({ ...validFrame, eyeX: '600' }),
    JSON.stringify({ ...validFrame, eyeY: 0 }),
    JSON.stringify({ ...validFrame, eyeY: -1 }),
    JSON.stringify({ ...validFrame, eyeY: 1800.5 }),
    JSON.stringify({ ...validFrame, scale: 0 }),
    JSON.stringify({ ...validFrame, scale: 0.009 }),
    JSON.stringify({ ...validFrame, scale: 20.01 }),
    JSON.stringify({ ...validFrame, scale: -1 }),
    JSON.stringify({ eyeX: 600, eyeY: 716, scale: 1 }),
    JSON.stringify({ ...validFrame, timelines: null }),
    JSON.stringify({ ...validFrame, timelines: {main:'平常', waiting:'loop'} }),
    JSON.stringify({ ...validFrame, timelines: {...validFrame.timelines, extra: 1} }),
    ...['joy', '平常', '差分用_waiting_loop', '', ' invalid'].map(timeline =>
      JSON.stringify({...validFrame, timelines: {...validFrame.timelines, lift: {...lift, timeline}}})),
    JSON.stringify({...validFrame, timelines: {...validFrame.timelines, lift: {...lift, fallbackFrames: 1}}}),
    JSON.stringify({...validFrame, timelines: {...validFrame.timelines, lift: {...lift, fallbackFrames: 256}}}),
    JSON.stringify({...validFrame, timelines: {...validFrame.timelines, lift: {...lift, fallbackFrames: 10.5}}}),
    JSON.stringify({...validFrame, timelines: {...validFrame.timelines, lift: {...lift, fallbackHeight: 0}}}),
    JSON.stringify({...validFrame, timelines: {...validFrame.timelines, lift: {...lift, fallbackHeight: 31}}}),
    JSON.stringify({...validFrame, timelines: {...validFrame.timelines, lift: {...lift, fallbackHeight: 1.5}}}),
    JSON.stringify({...validFrame, timelines: {...validFrame.timelines, lift: {...lift, extra: 1}}}),
    JSON.stringify({ ...validFrame, expressions: undefined }),
    JSON.stringify({ ...validFrame, expressions: {neutral: '平常'} }),
    JSON.stringify({ ...validFrame, expressions: {...validFrame.expressions, extra: 'x'} }),
    JSON.stringify({ ...validFrame, expressions: {...validFrame.expressions, neutral: 'wrong'} }),
    JSON.stringify({ ...validFrame, expressions: {...validFrame.expressions, smile: 'a\nb'} }),
    JSON.stringify({ ...validFrame, expressions: {...validFrame.expressions, smile: validFrame.timelines.waiting} }),
    JSON.stringify({ ...validFrame, expressions: {...validFrame.expressions, smile: validFrame.expressions.sad} }),
    JSON.stringify({ ...validFrame, expressions: {...validFrame.expressions, smile: undefined, wrong: 'a'} }),
    JSON.stringify({ ...validFrame, timelines: ['平常', 'waiting'] }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: '平常' } }),
    JSON.stringify({ ...validFrame, timelines: { waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: '', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: '   ', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: ' 平常', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: '平常 ', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: '\ufeff平常', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: '平常\ufeff', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, expressions: { ...validFrame.expressions, smile: '\ufeffjoy' } }),
    JSON.stringify({ ...validFrame, expressions: { ...validFrame.expressions, smile: 'joy\ufeff' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: 'a'.repeat(129), waiting: 'w' } }),
    ' '.repeat(8193 - Buffer.byteLength(serialized, 'utf8')) + serialized,
    JSON.stringify({ ...validFrame, timelines: { lift, main: '𠮷'.repeat(129), waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: '\u0085', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: '\ud800', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: 'a\nb', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: 'a\tb', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: 'a\x00b', waiting: 'w' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: 'a', waiting: 'b\x7fc' } }),
    JSON.stringify({ ...validFrame, timelines: { lift, main: 123, waiting: 'w' } }),
    JSON.stringify({ ...validFrame, eyes: undefined }),
    JSON.stringify({ ...validFrame, eyes: {} }),
    JSON.stringify({ ...validFrame, eyes: { circle_eyes: 30, star_eyes: 30 } }),
    JSON.stringify({ ...validFrame, eyes: { circle_eyes: 30, star_eyes: 38 } }),
    JSON.stringify({ ...validFrame, eyes: { circle_eyes: 30, star_eyes: 31 } }),
    JSON.stringify({ ...validFrame, eyes: { circle_eyes: 30, star_eyes: 34, extra: 36 } })
  ]
  for (const bad of invalidHeaders) {
    assert.throws(() => readFrame(bad, 'chocola'), TypeError, String(bad))
  }
  assert.equal(isLift(Object.assign(Object.create(lift), {a: 1, b: 2, c: 3})), false)
})

test('八人预载最多并发两份响应体，重复请求去重，解除配对取消在途并丢弃排队项', async t => {
  setupEnv(t)
  const requests: {url: string, signal: AbortSignal, finish(): void}[] = []
  t.mock.method(globalThis, 'fetch', async (url: string, init: RequestInit) => {
    const body = Promise.withResolvers<ArrayBuffer>()
    const response = psbResponseFor(url)
    response.arrayBuffer = () => body.promise
    const signal = init.signal!
    signal.addEventListener('abort', () => body.reject(signal.reason), {once:true})
    requests.push({url, signal, finish: () => body.resolve(new ArrayBuffer(0))})
    return response
  })
  const session = createIdleSession(1600, () => false)
  const ids = layoutFixture.actors.map(a => a.id)
  assert.equal(ids.length, 8)
  session.preload(ids)
  session.preload(ids)
  await flushAsync()
  assert.deepEqual(requests.map(r => r.url), ids.slice(0, 2).map(id => '/api/adv/idle/v1/' + id + '.psb'))
  requests[1].finish()
  await flushAsync()
  assert.equal(requests.length, 3)
  assert.equal(requests[2].url, '/api/adv/idle/v1/' + ids[2] + '.psb')
  session.destroy()
  await flushAsync()
  assert(requests[0].signal.aborted && requests[2].signal.aborted)
  assert.equal(requests.length, 3)
})

test('触屏按后续镜头提前解压，不绘制画外角色，跨档复用播放器', async t => {
  const env = setupEnv(t)
  const paths: string[] = []
  const loaded = Promise.withResolvers<void>()
  let opened = 0, draws = 0
  t.mock.method(globalThis, 'fetch', async (url: string) => {
    paths.push(url)
    return new Response(new Uint8Array(gzipSync(validPsb())), {headers:psbResponseFor(url).headers})
  })
  const session = createIdleSession(1600, () => false, async () => ({
    resize() {}, destroy() {},
    open(bytes) {
      assert.deepEqual(bytes,validPsb())
      opened++
      loaded.resolve()
      return {finish() {}, ...noLift, canTalk: false, silence() {}, draw() {draws++}}
    }
  }), true)
  session.preload(['vanilla','azuki'])
  await flushAsync()
  assert.deepEqual(paths,['/api/adv/idle/v1/vanilla.psb.gz','/api/adv/idle/v1/azuki.psb.gz'])
  assert.equal(opened,0)
  for (let i=0;i<2;i++) {
    const stage=session.attach(env.artEl)
    stage.prepare(['vanilla'])
    await loaded.promise
    assert.equal(opened,1)
    if (!i) assert.equal(draws,0)
    const img=env.makeImage('vanilla')
    const layer=stage.actor('vanilla',img as unknown as HTMLImageElement,false) as unknown as FakeElement
    env.art.append(layer)
    stage.sync()
    if (!i) assert.equal(draws,1)
    stage.destroy()
    session.preload(['vanilla','azuki'])
  }
  assert.equal(opened,1)
  assert.equal(paths.length,2)
  session.destroy()
})

test('触屏挂载合批后优先下载全部同屏及即将入镜角色，驱动瞬时失败保留压缩包且坏包可重拉', async t => {
  const env = setupEnv(t)
  const requests: {url: string, finish(resp: Response): void}[] = []
  t.mock.method(globalThis, 'fetch', async (url: string) => {
    const response = Promise.withResolvers<Response>()
    requests.push({url, finish: resp => response.resolve(resp)})
    return response.promise
  })
  let deviceAttempts = 0
  let opened = 0
  const firstDevice = Promise.withResolvers<Device>()
  const session = createIdleSession(1600, () => false, async () => {
    deviceAttempts++
    if (deviceAttempts === 1) return firstDevice.promise
    return {
      resize() {}, destroy() {},
      open(bytes) {
        assert.deepEqual(bytes, validPsb())
        opened++
        return {finish() {}, ...noLift, canTalk: false, silence() {}, draw() {}}
      }
    }
  }, true)

  const ids = layoutFixture.actors.map(a => a.id)
  assert.notEqual(ids[0], 'vanilla')
  assert.notEqual(ids[0], 'coconut')
  session.preload(ids)
  const stage = session.attach(env.artEl)
  // Two visible actors rendered synchronously in one mount must claim both slots
  // before the first off-screen actor in the manifest.
  stage.actor('vanilla', env.makeImage('vanilla') as unknown as HTMLImageElement, false)
  stage.actor('coconut', env.makeImage('coconut') as unknown as HTMLImageElement, false)
  stage.prepare(['azuki'])
  assert.equal(requests.length, 0)
  assert.equal(deviceAttempts, 1)
  await flushAsync()
  assert.deepEqual(
    requests.slice(0, 2).map(r => r.url),
    ['/api/adv/idle/v1/vanilla.psb.gz', '/api/adv/idle/v1/coconut.psb.gz']
  )

  // First device attempt fails while vanilla is awaiting it, so vanilla keeps
  // her valid gzip archive and reopens on retry without a second network
  // download. Corrupt gzip for coconut discards the archive so retry fetches again.
  const inflate = t.mock.method(Response.prototype, 'arrayBuffer')
  requests[0].finish(new Response(new Uint8Array(gzipSync(validPsb())), {headers: psbResponseFor(requests[0].url).headers}))
  requests[1].finish(new Response(new Uint8Array([1, 2, 3, 4]), {headers: psbResponseFor(requests[1].url).headers}))
  // The gzip worker may take more than a fixed number of event-loop turns.
  await t.waitFor(() => assert.equal(inflate.mock.callCount(), 2))
  await Promise.allSettled(inflate.mock.calls.map(call => call.result))
  firstDevice.reject(Error('transient device failure'))
  await t.waitFor(() => assert.equal(requests.length, 4))
  assert.equal(opened, 0)

  const beforeRetry = requests.filter(r => r.url.endsWith('/vanilla.psb.gz')).length
  const beforeCorruptRetry = requests.filter(r => r.url.endsWith('/coconut.psb.gz')).length
  assert.equal(beforeRetry, 1)
  assert.equal(beforeCorruptRetry, 1)

  // Complete remaining queued downloads or trigger preload retry directly.
  session.preload(['vanilla', 'coconut'])
  for (const pending of requests.slice(2)) {
    pending.finish(new Response(new Uint8Array(gzipSync(validPsb())), {headers: psbResponseFor(pending.url).headers}))
  }
  await t.waitFor(() => assert.equal(requests.filter(r => r.url.endsWith('/coconut.psb.gz')).length, 2))
  const coconutRetry = requests.filter(r => r.url.endsWith('/coconut.psb.gz'))
  coconutRetry[1].finish(new Response(new Uint8Array(gzipSync(validPsb())), {headers: psbResponseFor(coconutRetry[1].url).headers}))
  await t.waitFor(() => assert.equal(opened, 3))

  assert.equal(requests.filter(r => r.url.endsWith('/vanilla.psb.gz')).length, 1)
  session.destroy()
})

test('初始减少动态时只挂静态层，下载中暂停或失败后能重试原角色并恢复当前页', async t => {
  const env = setupEnv(t)
  let reduced = true, downloads = 0, draws = 0
  const first = Promise.withResolvers<Response>()
  t.mock.method(globalThis, 'fetch', async (url: string) => {
    downloads++
    if (downloads === 1) return first.promise
    if (downloads === 2) return new Response(null, {status:503})
    return psbResponseFor(url)
  })
  const session = createIdleSession(1600, () => reduced, async () => ({
    resize() {}, destroy() {},
    open() { return { finish() {}, ...noLift, canTalk: false, silence() {}, draw() { draws++ } } }
  }))
  const preload = () => session.preload(['vanilla'])
  preload()
  const stage = session.attach(env.artEl)
  const img = env.makeImage('vanilla')
  const layer = stage.actor('vanilla', img as unknown as HTMLImageElement, false) as unknown as FakeElement
  env.art.append(layer)
  stage.sync()
  assert.equal(downloads, 0)
  assert.equal(layer.children[1].hidden, true)
  reduced = false
  preload()
  reduced = true
  first.resolve(psbResponseFor('vanilla'))
  await flushAsync()
  assert.equal(draws, 0)
  reduced = false
  preload()
  await flushAsync()
  assert.equal(downloads, 2)
  assert.equal(img.style.visibility, '')
  preload()
  await flushAsync()
  env.tick(performance.now())
  assert.equal(draws, 1)
  assert.equal(layer.children[1].hidden, false)
  preload()
  assert.equal(downloads, 3)
  session.destroy()
})

test('单次驱动初始化失败后原角色和后续角色都可正常加载并绘制', async t => {
  const env = setupEnv(t)
  t.mock.method(globalThis, 'fetch', async (url: string) => psbResponseFor(url))

  let openDeviceCalls = 0
  const openedFrames: IdleFrame[] = []
  let drawCalls = 0
  let destroyCalls = 0

  const fakeOpenDevice: DeviceFactory = async () => {
    openDeviceCalls++
    if (openDeviceCalls === 1) throw Error('transient driver failure')
    const device: Device = {
      resize() {},
      destroy() { destroyCalls++ },
      open(_data, frame) {
        openedFrames.push(frame)
        return {
          finish() {}, ...noLift, canTalk: false, silence() {},
          draw() { drawCalls++ }
        }
      }
    }
    return device
  }

  const session = createIdleSession(1600, () => false, fakeOpenDevice)
  session.preload(['chocola'])
  await flushAsync()
  assert.equal(openDeviceCalls, 1)
  assert.equal(openedFrames.length, 0)

  session.preload(['chocola', 'vanilla'])
  await flushAsync()
  assert.equal(openDeviceCalls, 2)
  assert.deepEqual(openedFrames, [frameFor('chocola'), frameFor('vanilla')])

  const stage = session.attach(env.artEl, () => false)
  const img = env.makeImage('vanilla')
  const layer = stage.actor('vanilla', img as unknown as HTMLImageElement, false) as unknown as FakeElement
  env.art.append(layer)
  stage.sync()
  assert.equal(drawCalls, 1)
  assert.equal(layer.children[1].hidden, false)
  assert.equal(img.style.visibility, 'hidden')

  session.destroy()
  assert.equal(destroyCalls, 1)
})

test('createDevice 尚在途时调用 destroy，resolved 后立即释放 ready.destroy 且不创建播放器', async t => {
  setupEnv(t)
  t.mock.method(globalThis, 'fetch', async (url: string) => psbResponseFor(url))

  const deferred = Promise.withResolvers<Device>()
  let openDeviceCalls = 0
  let capturedSignal: AbortSignal | undefined
  let destroyCount = 0
  let openCount = 0

  const fakeOpenDevice: DeviceFactory = (_url, _source, signal) => {
    openDeviceCalls++
    capturedSignal = signal
    return deferred.promise
  }

  const session = createIdleSession(1600, () => false, fakeOpenDevice)
  session.preload(['chocola', 'vanilla'])
  await flushAsync()
  assert.equal(openDeviceCalls, 1)
  assert.equal(capturedSignal?.aborted, false)

  session.destroy()
  assert.equal(capturedSignal?.aborted, true)

  deferred.resolve({
    resize() {},
    destroy() { destroyCount++ },
    open() {
      openCount++
      return { finish() {}, ...noLift, canTalk: false, silence() {}, draw() {} }
    }
  })
  await flushAsync()

  assert.equal(destroyCount, 1)
  assert.equal(openCount, 0)
})

test('paused、document.hidden 和零宽舞台停止 rAF 空转，恢复后通过 wake 重启绘制并限帧', async t => {
  const env = setupEnv(t)
  t.mock.method(globalThis, 'fetch', async (url: string) => psbResponseFor(url))

  const elapsedCalls: number[] = []
  const fakeOpenDevice: DeviceFactory = async () => ({
    resize() {},
    destroy() {},
    open() {
      return {
        finish() {}, ...noLift, canTalk: false, silence() {},
        draw(ms) { elapsedCalls.push(ms) }
      }
    }
  })

  const session = createIdleSession(1600, () => false, fakeOpenDevice)
  session.preload(['vanilla'])
  await flushAsync()

  let paused = true
  const stage = session.attach(env.artEl, () => paused)
  const img = env.makeImage('vanilla')
  const layer = stage.actor('vanilla', img as unknown as HTMLImageElement, false) as unknown as FakeElement
  env.art.append(layer)

  // Paused during initial sync -> no draw and no rAF spin loop
  stage.sync()
  assert.equal(elapsedCalls.length, 0)
  assert.equal(env.queue.size, 0)
  stage.wake()
  assert.equal(env.queue.size, 0)

  // Unpause + wake -> renders and schedules next frame
  paused = false
  stage.wake()
  assert.equal(env.queue.size, 1)
  const t0 = performance.now() + 1000
  env.tick(t0)
  assert.deepEqual(elapsedCalls, [0])
  assert.equal(env.queue.size, 1)
  assert.equal(layer.children[1].hidden, false)
  assert.equal(img.style.visibility, 'hidden')

  // A callback before the next 60 Hz frame keeps rAF alive without drawing.
  env.tick(t0 + 10)
  assert.equal(elapsedCalls.length, 1)
  assert.equal(env.queue.size, 1)
  // Changing the background with the same actor must not force an extra
  // WebGL draw or discard the elapsed time on the pending frame.
  stage.sync()
  assert.deepEqual(elapsedCalls, [0])
  assert.equal(env.queue.size, 1)
  env.tick(t0 + 17)
  assert.deepEqual(elapsedCalls, [0, 17])
  assert.equal(env.queue.size, 1)

  // Tab hidden -> stops rAF without spinning
  env.doc.hidden = true
  env.tick(t0 + 80)
  assert.equal(elapsedCalls.length, 2)
  assert.equal(env.queue.size, 0)
  stage.wake()
  assert.equal(env.queue.size, 0)

  // Tab visible -> wake resumes cleanly with reset elapsed=0
  env.doc.hidden = false
  stage.wake()
  assert.equal(env.queue.size, 1)
  env.tick(t0 + 500)
  assert.deepEqual(elapsedCalls, [0, 17, 0])
  assert.equal(env.queue.size, 1)

  // Zero-width art (e.g. portrait rotate overlay) -> stops rAF without spinning
  env.art.offsetWidth = 0
  env.tick(t0 + 540)
  assert.equal(elapsedCalls.length, 3)
  assert.equal(env.queue.size, 0)

  // Art visible again -> wake resumes cleanly
  env.art.offsetWidth = 1280
  stage.wake()
  assert.equal(env.queue.size, 1)
  env.tick(t0 + 600)
  assert.deepEqual(elapsedCalls, [0, 17, 0, 0])

  session.destroy()
  assert.equal(env.queue.size, 0)
})

test('不同刷新率下每秒绘制 60 次并按实际时间推进，长停顿后不追帧', async t => {
  const env = setupEnv(t)
  t.mock.method(globalThis, 'fetch', async (url: string) => psbResponseFor(url))
  const elapsed: number[] = []
  const session = createIdleSession(1600, () => false, async () => ({
    resize() {}, destroy() {},
    open() {
      return { finish() {}, ...noLift, canTalk: false, silence() {}, draw(ms) { elapsed.push(ms) } }
    }
  }))
  session.preload(['vanilla'])
  await flushAsync()
  const stage = session.attach(env.artEl)
  const image = env.makeImage('vanilla') as unknown as HTMLImageElement
  env.artEl.append(stage.actor('vanilla', image, false))
  stage.wake()
  env.tick(0)
  assert.deepEqual(elapsed, [0])
  let start = 0
  for (const hz of [60, 90, 120, 144]) {
    elapsed.length = 0
    for (let i = 1; i <= hz; i++) env.tick(start + i * 1000 / hz)
    assert.equal(elapsed.length, 60, hz + ' Hz')
    assert.equal(elapsed.reduce((sum, ms) => sum + ms, 0), 1000)
    start += 1000
  }
  elapsed.length = 0
  env.tick(start + 500)
  env.tick(start + 508)
  env.tick(start + 517)
  assert.deepEqual(elapsed, [100, 17])
  session.destroy()
})

test('reduced() 隐藏画布、恢复静态立绘且不空转 rAF，关闭后可恢复绘制', async t => {
  const env = setupEnv(t)
  t.mock.method(globalThis, 'fetch', async (url: string) => psbResponseFor(url))

  let draws = 0
  const fakeOpenDevice: DeviceFactory = async () => ({
    resize() {},
    destroy() {},
    open() {
      return { finish() {}, ...noLift, canTalk: false, silence() {}, draw() { draws++ } }
    }
  })

  let isReduced = false
  const session = createIdleSession(1600, () => isReduced, fakeOpenDevice)
  session.preload(['vanilla'])
  await flushAsync()

  const stage = session.attach(env.artEl, () => false)
  const img = env.makeImage('vanilla')
  const layer = stage.actor('vanilla', img as unknown as HTMLImageElement, false) as unknown as FakeElement
  env.art.append(layer)
  stage.sync()
  assert.equal(draws, 1)
  assert.equal(layer.children[1].hidden, false)
  assert.equal(img.style.visibility, 'hidden')
  assert.equal(env.queue.size, 1)

  // Enabling reduced motion on queued tick hides canvas and halts rAF
  isReduced = true
  env.tick(performance.now() + 1000)
  assert.equal(draws, 1)
  assert.equal(layer.children[1].hidden, true)
  assert.equal(img.style.visibility, '')
  assert.equal(env.queue.size, 0)

  // Calling wake while reduced does not schedule rAF
  stage.wake()
  assert.equal(env.queue.size, 0)

  // Disabling reduced motion resumes drawing via wake
  isReduced = false
  stage.wake()
  assert.equal(env.queue.size, 1)
  env.tick(performance.now() + 2000)
  assert.equal(draws, 2)
  assert.equal(layer.children[1].hidden, false)
  assert.equal(img.style.visibility, 'hidden')

  // Enabling reduced motion + immediate wake cancels queued rAF and hides canvas immediately
  isReduced = true
  stage.wake()
  assert.equal(env.queue.size, 0)
  assert.equal(layer.children[1].hidden, true)
  assert.equal(img.style.visibility, '')

  session.destroy()
})

test('actor 仅包装授权地址、跨页复用图层、区分退场显隐并在 prune 时清理离场画布', async t => {
  const env = setupEnv(t)
  t.mock.method(globalThis, 'fetch', async (url: string) => psbResponseFor(url))

  const draws = new Map<string, number>()
  let nextActor = ''
  const fakeOpenDevice: DeviceFactory = async () => ({
    resize() {},
    destroy() {},
    open(_data, _frame, target) {
      const tag = nextActor
      return {
        finish() {}, ...noLift, canTalk: false, silence() {},
        draw() {
          draws.set(tag, (draws.get(tag) ?? 0) + 1)
          void target
        }
      }
    }
  })

  const session = createIdleSession(1600, () => false, fakeOpenDevice)
  nextActor = 'vanilla'
  session.preload(['vanilla'])
  await flushAsync()
  nextActor = 'chocola'
  session.preload(['chocola'])
  await flushAsync()

  const stage = session.attach(env.artEl, () => false)

  // Non-authorized image URL stays unwrapped
  const external = env.makeImage('vanilla', '/assets/vanilla.png')
  assert.equal(stage.actor('vanilla', external as unknown as HTMLImageElement, false), external)

  // Authorized image gets wrapped and reused across pages
  const vanillaImg = env.makeImage('vanilla')
  const vanillaLayer = stage.actor('vanilla', vanillaImg as unknown as HTMLImageElement, false) as unknown as FakeElement
  assert.equal(vanillaLayer.tag, 'div')
  assert.equal(vanillaLayer.className, 'adv-actor')
  assert.equal(vanillaLayer.style.aspectRatio, '1200/1800')
  assert.equal(vanillaImg.className, '')
  assert.equal(vanillaLayer.children[0], vanillaImg)
  assert.equal(stage.actor('vanilla', vanillaImg as unknown as HTMLImageElement, false), vanillaLayer)

  env.art.append(vanillaLayer)
  stage.sync()
  assert.equal(draws.get('vanilla'), 1)
  assert.equal(vanillaLayer.children[1].hidden, false)

  // An exiting actor keeps its visible frame while the layer travels off screen.
  assert.equal(stage.actor('vanilla', vanillaImg as unknown as HTMLImageElement, true), vanillaLayer)
  // Exiting actor whose canvas is STILL hidden is suppressed so it does not pop in mid-exit
  const chocolaImg = env.makeImage('chocola')
  const chocolaLayer = stage.actor('chocola', chocolaImg as unknown as HTMLImageElement, true) as unknown as FakeElement
  env.art.append(chocolaLayer)
  stage.sync()
  assert.equal(draws.get('vanilla'), 1)
  env.tick(performance.now() + 50)
  assert.equal(draws.get('vanilla'), 1)
  assert.equal(vanillaLayer.children[1].hidden, false)
  assert.equal(draws.get('chocola') ?? 0, 0)
  assert.equal(chocolaLayer.children[1].hidden, true)
  assert.equal(chocolaImg.style.visibility, '')

  // Removing exiting layers from art and calling prune detaches canvases and restores visibility
  const vanillaCanvas = vanillaLayer.children[1]
  vanillaLayer.remove()
  chocolaLayer.remove()
  stage.prune()
  assert.equal(vanillaCanvas.parentElement, null)
  assert.equal(vanillaImg.style.visibility, '')
  stage.sync()
  assert.equal(env.queue.size, 0)

  session.destroy()
})

test('两人目标独立，晚到模型只恢复当前分支，退场重入和回放不沿用旧画布', async t => {
  const env = setupEnv(t)
  const late = Promise.withResolvers<Response>()
  const draws: [number, string | null, string | null, boolean][] = []
  let opened = 0
  t.mock.method(globalThis, 'fetch', async (url: string) => url.endsWith('vanilla.psb') ? late.promise : psbResponseFor(url))
  const session = createIdleSession(1600, () => false, async () => ({
    resize() {}, destroy() {},
    open() {
      const player = ++opened
      return { finish() {}, ...noLift, canTalk: false, silence() {}, draw(_ms, target, eye, restore) { draws.push([player, target, eye, restore]) } }
    }
  }))
  session.preload(['vanilla', 'chocola'])
  await flushAsync()
  assert.equal(opened, 1)
  function show(stage: ReturnType<typeof session.attach>, id: string) {
    const img = env.makeImage(id) as unknown as HTMLImageElement
    const layer = stage.actor(id, img, false) as unknown as FakeElement
    env.art.append(layer)
    return layer
  }
  const old = session.attach(env.artEl)
  show(old, 'vanilla')
  old.expression('vanilla', 'sad', null, false)
  old.sync()
  const stage = session.attach(env.artEl)
  show(stage, 'chocola')
  const first = show(stage, 'vanilla')
  stage.expression('vanilla', 'neutral', null, false)
  stage.expression('chocola', 'smile', 'star_eyes', false)
  stage.sync()
  assert.deepEqual(draws, [[1, 'smile', 'star_eyes', true]])
  assert(stage.canPresent('chocola'))
  assert(!stage.canPresent('vanilla'))
  stage.expression('vanilla', 'surprise', 'circle_eyes', false)
  old.expression('vanilla', 'sad', null, true)
  old.sync()
  late.resolve(psbResponseFor('vanilla'))
  await flushAsync()
  assert(!stage.canPresent('vanilla'))
  const now = performance.now()
  env.tick(now + 100)
  assert(stage.canPresent('vanilla'))
  assert.deepEqual(draws.slice(-2), [[1, 'smile', 'star_eyes', false], [2, 'surprise', 'circle_eyes', true]])
  stage.expression('chocola', 'sad', null, false)
  env.tick(now + 200)
  assert.deepEqual(draws.slice(-2), [[1, 'sad', null, false], [2, 'surprise', 'circle_eyes', false]])
  first.remove()
  stage.prune()
  assert(!stage.canPresent('vanilla'))
  const next = show(stage, 'vanilla')
  assert.equal(next.children[1].hidden, true)
  stage.expression('vanilla', 'smile', null, false)
  stage.sync()
  assert.deepEqual(draws.at(-1), [2, 'smile', null, true])
  assert.equal(next.children[1].hidden, false)
  stage.expression('vanilla', null, null, true)
  stage.sync()
  assert.deepEqual(draws.at(-1), [2, null, null, true])
  assert.equal(opened, 2)
  session.destroy()
})

test('微跳只交给当前可见的模型，减少动态、离场和卸载会撤销播放', async t => {
  const env = setupEnv(t)
  t.mock.method(globalThis, 'fetch', async (url: string) => psbResponseFor(url))
  let reduced = false, playing = false, starts = 0, stops = 0
  const session = createIdleSession(1600, () => reduced, async () => ({
    resize() {}, destroy() {},
    open() {
      return {
        finish() {}, canTalk: false, silence() {}, draw() {},
        startLift() { starts++; playing = true; return true },
        stopLift() { stops++; playing = false },
        get lifting() { return playing }
      }
    }
  }))
  session.preload(['vanilla'])
  const stage = session.attach(env.artEl)
  const img = env.makeImage('vanilla') as unknown as HTMLImageElement
  const layer = stage.actor('vanilla', img, false) as unknown as FakeElement
  env.art.append(layer)
  stage.sync()
  assert(!stage.startLift('vanilla'))
  await flushAsync()
  assert(!stage.startLift('vanilla'))
  env.tick(performance.now() + 100)
  assert(!stage.lifting())
  assert(stage.startLift('vanilla'))
  assert(stage.lifting())
  reduced = true
  stage.wake()
  assert(!stage.lifting())
  reduced = false
  stage.sync()
  assert(!stage.lifting())
  assert(stage.startLift('vanilla'))
  layer.remove()
  stage.prune()
  assert(!playing)
  env.art.append(stage.actor('vanilla', img, false) as unknown as FakeElement)
  stage.sync()
  assert(stage.startLift('vanilla'))
  session.destroy()
  assert(!playing)
  assert.equal(starts, 3)
  assert.equal(stops, 3)
})

test('微跳切换目标先停前一位，startLift 或 stopLift 抛错时回退静态立绘', async t => {
  const env = setupEnv(t)
  t.mock.method(globalThis, 'fetch', async (url: string) => psbResponseFor(url))
  const events: string[] = []
  let failStart = false, failStop = false
  let opened = 0
  const session = createIdleSession(1600, () => false, async () => ({
    resize() {}, destroy() {},
    open() {
      const id = ++opened
      let active = false
      return {
        finish() { events.push(`finish:${id}`); active = false },
        canTalk: false, silence() {}, draw() {},
        startLift() {
          if (failStart) throw Error('start boom')
          events.push(`start:${id}`)
          active = true
          return true
        },
        stopLift() {
          if (failStop) throw Error('stop boom')
          events.push(`stop:${id}`)
          active = false
        },
        get lifting() { return active }
      }
    }
  }))
  session.preload(['vanilla', 'chocola'])
  const stage = session.attach(env.artEl)
  const vImg = env.makeImage('vanilla') as unknown as HTMLImageElement
  const cImg = env.makeImage('chocola') as unknown as HTMLImageElement
  env.art.append(stage.actor('vanilla', vImg, false) as unknown as FakeElement)
  env.art.append(stage.actor('chocola', cImg, false) as unknown as FakeElement)
  await flushAsync()
  env.tick(performance.now() + 100)
  assert(stage.startLift('vanilla'))
  assert(stage.startLift('chocola'))
  assert.deepEqual(events, ['start:1', 'stop:1', 'start:2'])

  failStop = true
  stage.stopLift()
  assert(!stage.lifting())
  assert.equal((cImg as unknown as FakeElement).style.visibility, '')
  assert.equal(events.at(-1), 'finish:2')

  failStop = false
  failStart = true
  assert(!stage.startLift('vanilla'))
  assert(!stage.lifting())
  assert.equal((vImg as unknown as FakeElement).style.visibility, '')
  assert.equal(events.at(-1), 'finish:1')
  session.destroy()
})

test('口型只采样本页发言者，晚到、退场冻结、跨档复用与减少动态时不残留', async t => {
  const env = setupEnv(t)
  const late = Promise.withResolvers<Response>()
  t.mock.method(globalThis, 'fetch', async (url: string) => url.endsWith('vanilla.psb') ? late.promise : psbResponseFor(url))
  const draws: [number, number][] = []
  const closed: number[] = []
  let reduced = false, opened = 0
  const session = createIdleSession(1600, () => reduced, async () => ({
    resize() {}, destroy() {},
    open() {
      const id = ++opened
      return {
        finish() {}, ...noLift, canTalk: id === 2,
        draw(_ms, _target, _eye, _restore, aperture) { draws.push([id, aperture]) },
        silence() { closed.push(id) }
      }
    }
  }))
  session.preload(['chocola', 'vanilla'])
  await flushAsync()
  const stage = session.attach(env.artEl)
  const a = env.makeImage('chocola') as unknown as HTMLImageElement
  const b = env.makeImage('vanilla') as unknown as HTMLImageElement
  env.art.append(stage.actor('chocola', a, false) as unknown as FakeElement,
    stage.actor('vanilla', b, false) as unknown as FakeElement)
  stage.sync()
  assert.equal(stage.mouth('chocola', 1), false) // no speech variable
  stage.silence()
  assert.equal(stage.mouth('vanilla', 2), false) // still downloading
  stage.silence()
  late.resolve(psbResponseFor('vanilla'))
  await flushAsync()
  assert.equal(stage.mouth('vanilla', 3), false) // ready, but not yet visible
  const now = performance.now()
  env.tick(now + 100)
  assert.deepEqual(draws.slice(-2), [[1, 0], [2, 3]])
  assert.equal(stage.mouth('vanilla', 4), true)
  env.tick(now + 200)
  assert.deepEqual(draws.slice(-2), [[1, 0], [2, 4]])
  // A zero sample hasn't reached the throttled renderer yet.
  stage.mouth('vanilla', 0)
  stage.actor('vanilla', b, true)
  assert.equal(stage.mouth('vanilla', 5), false)
  assert.deepEqual(closed, [1, 2])
  env.tick(now + 300)
  assert.deepEqual(draws.at(-1), [1, 0])
  stage.actor('vanilla', b, false)
  stage.sync()
  assert.deepEqual(draws.at(-1), [2, 0])
  assert.equal(stage.mouth('vanilla', 4), true)
  env.tick(now + 400)
  reduced = true
  stage.wake()
  assert.deepEqual(closed, [1, 2, 2])
  assert.equal(stage.mouth('vanilla', 5), false)
  reduced = false
  stage.sync()
  assert.deepEqual(draws.at(-1), [2, 0])
  stage.mouth('vanilla', 3)
  env.tick(now + 500)
  const replacement = session.attach(env.artEl)
  env.art.append(replacement.actor('vanilla', b, false) as unknown as FakeElement)
  assert.equal(stage.mouth('vanilla', 5), false)
  replacement.sync()
  assert.deepEqual(draws.at(-1), [2, 0])
  assert.deepEqual(closed, [1, 2, 2, 2])
  assert.equal(opened, 2)
  session.destroy()
})

test('createDevice 内存不足回退至 512 MiB、使用帧时间轴且每帧 draw 不调用 gl.getError', async t => {
  let lost = false
  let loseContextCalls = 0
  let getErrorCalls = 0
  const timelines: [string, number][] = []
  const stopped: string[] = []
  const playing = new Set<string>()
  const updates: number[] = []
  const names = ['base_idle', 'joy', 'surprised', 'down']
  const variables = ['face_mouth', 'face_eye_open', 'face_talk']
  const vertical: number[] = []
  const eyeWrites: number[] = []
  const eyeOps: string[] = []
  const differences: [number, string, string, number, number, number][] = []
  const samples: number[] = []
  let broken = false
  let liftPlayable = true, liftLoop = false, liftTotalFrames = 31
  let drawToTextureCalls = 0
  const memoryAttempts: number[] = []
  const canvasListeners = new Map<string, ((event: Event) => void)[]>()

  class FakeWebGL {
    NO_ERROR = 0
    VERTEX_SHADER = 1
    FRAGMENT_SHADER = 2
    LINK_STATUS = 3
    ARRAY_BUFFER = 4
    STATIC_DRAW = 5
    FRAMEBUFFER = 6
    SCISSOR_TEST = 7
    BLEND = 8
    STENCIL_TEST = 9
    FLOAT = 10
    TEXTURE0 = 11
    TEXTURE_2D = 12
    TEXTURE_MIN_FILTER = 13
    TEXTURE_MAG_FILTER = 14
    LINEAR = 15
    TEXTURE_WRAP_S = 16
    TEXTURE_WRAP_T = 17
    CLAMP_TO_EDGE = 18
    TRIANGLES = 19
    drawingBufferWidth = 256
    drawingBufferHeight = 384

    isContextLost() { return lost }
    getError() { getErrorCalls++; return 0 }
    getExtension(name: string) {
      if (name !== 'WEBGL_lose_context') return null
      return { loseContext() { lost = true; loseContextCalls++ } }
    }
    createProgram() { return {} }
    createShader() { return {} }
    shaderSource() {}
    compileShader() {}
    attachShader() {}
    deleteShader() {}
    bindAttribLocation() {}
    linkProgram() {}
    getProgramParameter() { return true }
    createBuffer() { return {} }
    bindBuffer() {}
    bufferData() {}
    bindFramebuffer() {}
    viewport() {}
    disable() {}
    useProgram() {}
    enableVertexAttribArray() {}
    vertexAttribPointer() {}
    activeTexture() {}
    bindTexture() {}
    texParameteri() {}
    drawArrays() {}
  }

  const fakeGl = new FakeWebGL()
  const fakeScript = {
    src: '',
    onload: null as (() => void) | null,
    onerror: null as (() => void) | null,
    createDevice(config: { TOTAL_MEMORY: number }) {
      memoryAttempts.push(config.TOTAL_MEMORY)
      if (config.TOTAL_MEMORY === 1024 ** 3) throw new RangeError('OOM')
      return {
        GL: {
          init() {},
          createContext() { return 1 },
          makeContextCurrent() {},
          contexts: [undefined, { GLctx: fakeGl }]
        },
        EmoteDevice_Initialize() {},
        EmoteDevice_Finish() {},
        EmoteDevice_ChangeFrameBufferSize() {},
        EmoteDevice_SetMaskMode() {},
        EmoteDevice_SetProtectTranslucentTextureColor() {},
        EmoteDevice_SetMaskRegionClipping() {},
        EmoteDevice_CreateEmoteTexture2() { return 7 },
        EmoteDevice_DeleteEmoteTexture2() {},
        EmoteDevice_GetEmoteTexture2Tex() { return {} },
        EmotePlayer_Initialize() { return 11 },
        EmotePlayer_GetCharaProfile() { return 0 },
        EmotePlayer_SetMeshDivisionRatio() {},
        EmotePlayer_SetCoord() {},
        EmotePlayer_SetScale() {},
        EmotePlayer_SetColor() {},
        EmotePlayer_SetVariable(_id: number, key: string, value: number) {
          if (key === 'move_UD') vertical.push(value)
          if (key === 'face_eye_open') {
            eyeWrites.push(value)
            eyeOps.push('eye:' + value)
          }
        },
        EmotePlayer_CountVariables() { return variables.length },
        EmotePlayer_GetVariableLabelAt(_id: number, index: number) { return variables[index] },
        EmotePlayer_SetVariableDiff(...args: [number, string, string, number, number, number]) {
          if (broken && args[3]) throw Error('unsupported')
          differences.push(args)
        },
        EmotePlayer_CountMainTimelines() { return names.length },
        EmotePlayer_GetMainTimelineLabelAt(_id: number, i: number) { return names[i] },
        EmotePlayer_IsTimelinePlaying(_id: number, name: string) { return playing.has(name) ? 1 : 0 },
        EmotePlayer_IsLoopTimeline(_id: number, name: string) {
          return name === 'blink_loop' || (name === lift.timeline && liftLoop) ? 1 : 0
        },
        EmotePlayer_GetTimelineTotalFrameCount(_id: number, name: string) {
          assert(playing.has(name))
          return name === lift.timeline ? liftTotalFrames : 31
        },
        EmotePlayer_PlayTimeline(_id: number, name: string, flags: number) {
          timelines.push([name, flags])
          eyeOps.push('play:' + name)
          if (name !== lift.timeline || liftPlayable) playing.add(name)
        },
        EmotePlayer_StopTimeline(_id: number, name: string) {
          stopped.push(name)
          eyeOps.push('stop:' + name)
          playing.delete(name)
        },
        EmotePlayer_Update(_id: number, frames: number) {
          samples.push(differences.at(-1)?.[3] ?? -1)
          updates.push(frames)
          if (frames >= 31) for (const name of names) playing.delete(name)
        },
        EmotePlayer_DrawToTexture2() { drawToTextureCalls++ },
        EmotePlayer_Finish() {}
      }
    },
    remove() {}
  }

  let frames = 0
  const fakeDoc = {
    body: { append() { frames++ } },
    head: {
      append(node: typeof fakeScript) {
        queueMicrotask(() => node.onload?.())
      }
    },
    createElement(tag: string) {
      if (tag === 'iframe') return {contentDocument: fakeDoc, remove() { frames-- }}
      if (tag === 'script') return fakeScript
      return {
        width: 0,
        height: 0,
        getContext(kind: string) {
          return kind === 'webgl' ? fakeGl : null
        },
        addEventListener(type: string, fn: (event: Event) => void) {
          const list = canvasListeners.get(type) ?? []
          list.push(fn)
          canvasListeners.set(type, list)
        },
        removeEventListener(type: string, fn: (event: Event) => void) {
          canvasListeners.set(type, (canvasListeners.get(type) ?? []).filter(item => item !== fn))
        }
      }
    }
  }

  for (const [name, value] of Object.entries({ document: fakeDoc, WebGLRenderingContext: FakeWebGL })) {
    const prior = Object.getOwnPropertyDescriptor(globalThis, name)
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true })
    t.after(() => {
      if (prior) Object.defineProperty(globalThis, name, prior)
      else Reflect.deleteProperty(globalThis, name)
    })
  }

  const controller = new AbortController()
  const url = '/api/adv/idle/v1/vanilla.js'
  const discarded = new AbortController()
  await prepareDriver(url, discarded.signal)
  discarded.abort()
  assert.equal(frames, 0)
  const prepared = await prepareDriver(url, controller.signal)
  assert.equal(frames, 1)
  assert.equal(memoryAttempts.length, 0)
  assert.equal(canvasListeners.size, 0)
  const device = await createDevice(url, { width: 1200, height: 1800 }, controller.signal, prepared)
  assert.equal(frames, 1)
  assert.deepEqual(memoryAttempts, [1024 ** 3, 512 * 1024 * 1024])

  const drawImageCalls: number[] = []
  const target = {
    width: 0,
    height: 0,
    getContext(kind: string) {
      if (kind !== '2d') return null
      return { globalCompositeOperation: '', drawImage() { drawImageCalls.push(1) } }
    }
  } as unknown as HTMLCanvasElement

  const customFrame: IdleFrame = {
    eyeX: 500,
    eyeY: 600,
    scale: 1.2,
    timelines: { lift, main: 'base_idle', waiting: 'blink_loop' },
    expressions: {...validFrame.expressions, neutral: 'base_idle'},
    eyes: { circle_eyes: 30, star_eyes: 34 }
  }
  device.resize(512)
  assert.throws(() => device.open(validPsb(), {
    ...customFrame, expressions: {...customFrame.expressions, sad: 'missing'}
  }, target), /表情主轨不存在/)
  names.push('blink_loop')
  assert.throws(() => device.open(validPsb(), {
    ...customFrame, timelines: { lift, main: 'blink_loop', waiting: 'other_loop' },
    expressions: {...customFrame.expressions, neutral: 'blink_loop'}
  }, target), /表情主轨不可用/)
  names.pop()
  timelines.length = 0
  playing.clear()
  const player = device.open(validPsb(), customFrame, target)
  assert.equal(player.canTalk, true)
  assert.deepEqual(timelines, [['base_idle', 1], ['blink_loop', 3]])

  // Hot-path draw must not call gl.getError()
  const errorsBeforeDraw = getErrorCalls
  player.draw(16, 'smile', null, false, 0)
  player.draw(33, 'smile', null, false, 0)
  assert.equal(getErrorCalls, errorsBeforeDraw)
  assert.equal(drawImageCalls.length, 2)
  assert.deepEqual(updates, [.96, 1.98])
  // Settle a transition in flight, then hold its last pose without restarting.
  player.draw(0, 'smile', null, true, 2)
  assert(!playing.has('joy'))
  player.draw(33, 'smile', null, false, 2)
  player.draw(0, 'surprise', null, true, 4)
  player.draw(0, null, null, true, 0)
  player.draw(16, 'neutral', null, false, 0)
  assert.deepEqual(updates.slice(2), [31, 1.98, 31, 31, .96])
  assert.deepEqual(samples, [0, 0, 2, 2, 4, 0, 0])
  player.draw(16, 'neutral', null, false, 3)
  player.silence()
  player.silence()
  assert.deepEqual(updates.slice(7), [.96, 0])
  assert.deepEqual(differences, [0, 2, 4, 0, 3, 0].map(value => [11, 'ADV', 'face_talk', value, 0, 0]))
  target.hidden = true
  player.draw(0, 'neutral', null, true, 0)
  target.hidden = false
  assert.equal(differences.length, 7)
  assert.deepEqual(stopped, ['base_idle', 'joy', 'surprised'])
  assert.deepEqual(timelines, [['base_idle', 1], ['blink_loop', 3], ['joy', 1], ['surprised', 1], ['base_idle', 1]])
  assert.deepEqual([...playing], ['blink_loop'])
  for (const bad of ['unknown', 'toString', 'constructor', '__proto__']) {
    assert.throws(() => player.draw(0, bad, null, false, 0), /表情目标不可用/)
    assert.throws(() => player.draw(0, 'neutral', bad, false, 0), /特殊眼型目标不可用/)
  }

  // Comic-eye overlay: snap on same base, re-pin across base change, switch slot cleanly,
  // reset to 0 and replay base when clearing so eyes return cleanly without flashing other slots.
  const timelinesBeforeEye = timelines.length
  eyeWrites.length = 0
  eyeOps.length = 0
  player.draw(16, 'neutral', 'circle_eyes', false, 0)
  assert.equal(timelines.length, timelinesBeforeEye)
  assert.deepEqual(eyeWrites, [30])
  assert.deepEqual(eyeOps, ['eye:30'])
  player.draw(16, 'neutral', 'circle_eyes', false, 0)
  assert.deepEqual(eyeWrites, [30])
  assert.deepEqual(eyeOps, ['eye:30'])
  player.draw(16, 'neutral', 'star_eyes', false, 0)
  assert.equal(timelines.length, timelinesBeforeEye)
  assert.deepEqual(eyeWrites, [30, 34])
  assert.deepEqual(eyeOps, ['eye:30', 'eye:34'])
  player.draw(16, 'smile', 'star_eyes', false, 0)
  assert.equal(timelines.length, timelinesBeforeEye + 1)
  assert.deepEqual(timelines.at(-1), ['joy', 1])
  assert.deepEqual(eyeWrites, [30, 34, 34])
  assert.deepEqual(eyeOps.slice(-3), ['stop:base_idle', 'play:joy', 'eye:34'])
  player.draw(16, 'smile', null, false, 0)
  assert.equal(timelines.length, timelinesBeforeEye + 2)
  assert.deepEqual(timelines.at(-1), ['joy', 1])
  assert.deepEqual(eyeWrites, [30, 34, 34, 0])
  assert.deepEqual(eyeOps.slice(-3), ['stop:joy', 'eye:0', 'play:joy'])
  player.draw(0, 'neutral', null, true, 0)

  // Missing channels and a broken optional API only disable speech or comic eyes.
  variables.pop()
  const silent = device.open(validPsb(), customFrame, target)
  assert.equal(silent.canTalk, false)
  silent.draw(16, 'sad', null, false, 2)
  silent.finish()
  const eyeIndex = variables.indexOf('face_eye_open')
  variables.splice(eyeIndex, 1)
  const noEyeWritesBefore = eyeWrites.length
  const noEyePlayer = device.open(validPsb(), customFrame, target)
  noEyePlayer.draw(16, 'neutral', 'circle_eyes', false, 0)
  noEyePlayer.draw(16, 'smile', null, false, 0)
  assert.equal(eyeWrites.length, noEyeWritesBefore)
  noEyePlayer.finish()
  variables.splice(eyeIndex, 0, 'face_eye_open')
  player.draw(16, 'smile', null, false, 2)
  broken = true
  player.draw(33, 'smile', null, false, 3)
  assert.equal(player.canTalk, false)
  assert.deepEqual(differences.slice(7).map(args => args[3]), [2, 0])
  assert.deepEqual(updates.slice(-2), [.96, 1.98])

  // A missing jump track can still move inside the player. A model without
  // the vertical channel leaves the whole gesture to the static stage.
  assert(!player.startLift())
  variables.push('move_UD', 'face_talk')
  const fallback = device.open(validPsb(), customFrame, target)
  assert(fallback.startLift())
  fallback.draw(250, null, null, false, 0)
  assert.equal(vertical.at(-1), -lift.fallbackHeight)
  fallback.stopLift()
  assert(!fallback.lifting)
  assert.equal(vertical.at(-1), 0)
  assert(fallback.startLift())
  fallback.draw(250, null, null, false, 0)
  assert.equal(vertical.at(-1), -lift.fallbackHeight)
  fallback.draw(250, null, null, false, 0)
  assert.equal(vertical.at(-1), 0)
  assert(!fallback.lifting)
  assert(!playing.has(lift.timeline))
  fallback.finish()

  broken = false
  names.push(lift.timeline)
  // A configured curve has exclusive ownership even when a native track exists.
  const sampled = device.open(validPsb(), {
    ...customFrame, timelines: {...customFrame.timelines, lift: {heightsMilli: [0, 500, 2000, 750, 0, 0]}}
  }, target)
  sampled.draw(0, null, null, true, 0)
  assert(sampled.startLift())
  sampled.draw(25, 'smile', null, false, 2, {head_LR: 3})
  assert.equal(vertical.at(-1), -1.25)
  sampled.silence()
  assert.equal(vertical.at(-1), -1.25)
  sampled.draw(25, 'surprise', null, false, 0)
  assert.equal(vertical.at(-1), -.75)
  sampled.draw(25, 'surprise', null, false, 0)
  assert(Object.is(vertical.at(-1), 0))
  assert(sampled.lifting && !playing.has(lift.timeline))
  sampled.stopLift()
  assert(!sampled.lifting)
  assert.equal(vertical.at(-1), 0)
  assert(sampled.startLift())
  sampled.draw(100, null, null, false, 0)
  assert(!sampled.lifting)
  assert.equal(vertical.at(-1), 0)
  assert(!timelines.some(([name]) => name === lift.timeline))
  sampled.finish()
  const jumper = device.open(validPsb(), customFrame, target)
  jumper.draw(0, null, null, true, 0)
  // Unplayable, looping or zero-length lift timelines roll back and return false.
  liftPlayable = false
  assert(!jumper.startLift())
  assert(!jumper.lifting)
  liftPlayable = true
  liftLoop = true
  assert(!jumper.startLift())
  assert(!jumper.lifting && !playing.has(lift.timeline) && stopped.at(-1) === lift.timeline && vertical.at(-1) === 0)
  liftLoop = false
  liftTotalFrames = 0
  assert(!jumper.startLift())
  assert(!jumper.lifting && !playing.has(lift.timeline) && stopped.at(-1) === lift.timeline && vertical.at(-1) === 0)
  liftTotalFrames = 31

  assert(jumper.startLift())
  assert.deepEqual(timelines.at(-1), [lift.timeline, 1])
  jumper.draw(250, 'smile', null, false, 3)
  jumper.draw(200, 'surprise', null, false, 1)
  assert(jumper.lifting)
  assert(playing.has(lift.timeline) && playing.has('surprised') && playing.has('blink_loop'))
  // Re-entering startLift resets an active jump even if the new attempt fails.
  liftPlayable = false
  assert(!jumper.startLift())
  assert(!jumper.lifting && !playing.has(lift.timeline) && vertical.at(-1) === 0)
  liftPlayable = true
  assert(jumper.startLift())
  jumper.draw(200, 'surprise', null, false, 1)
  jumper.stopLift()
  assert(!jumper.lifting)
  assert.equal(stopped.at(-1), lift.timeline)
  assert.equal(vertical.at(-1), 0)
  assert.equal(samples.at(-1), 1)
  assert(playing.has('surprised') && playing.has('blink_loop'))
  assert(jumper.startLift())
  jumper.draw(520, 'surprise', null, false, 0)
  assert(!jumper.lifting)
  assert(!playing.has(lift.timeline))
  assert(playing.has('blink_loop'))
  assert(jumper.startLift())

  // webglcontextlost immediately prevents further draws and lift SDK calls
  let prevented = false
  for (const listener of canvasListeners.get('webglcontextlost') ?? []) {
    listener({ preventDefault() { prevented = true } } as unknown as Event)
  }
  assert.equal(prevented, true)
  const drawsBeforeLoss = drawToTextureCalls
  const stopsBeforeLoss = stopped.length
  const timelinesBeforeLoss = timelines.length
  assert.throws(() => jumper.stopLift(), /待机绘制失败/)
  assert(!jumper.lifting)
  assert.equal(drawToTextureCalls, drawsBeforeLoss)
  assert.equal(stopped.length, stopsBeforeLoss)
  assert(!jumper.startLift())
  assert.equal(timelines.length, timelinesBeforeLoss)
  jumper.finish()
  assert.throws(() => player.draw(16, 'smile', null, false, 0), /待机绘制失败/)

  player.finish()
  device.destroy()
  assert.equal(frames, 0)
  assert.equal(loseContextCalls, 1)
  assert.equal((canvasListeners.get('webglcontextlost') ?? []).length, 0)
})

test('createDevice 初始化失败时立即释放 WebGL 上下文并移除监听', async t => {
  let lost = false
  let loseContextCalls = 0
  const canvasListeners = new Map<string, ((event: Event) => void)[]>()

  class FakeWebGL {
    isContextLost() { return lost }
    getExtension(name: string) {
      if (name !== 'WEBGL_lose_context') return null
      return { loseContext() { lost = true; loseContextCalls++ } }
    }
  }
  const fakeGl = new FakeWebGL()
  let frames = 0
  let pending = false
  const fakeDoc = {
    body: { append() { frames++ } },
    head: {
      append(node: { onerror: (() => void) | null }) {
        if (!pending) queueMicrotask(() => node.onerror?.())
      }
    },
    createElement(tag: string) {
      if (tag === 'iframe') return {contentDocument: fakeDoc, remove() { frames-- }}
      if (tag === 'script') return { src: '', onload: null, onerror: null, remove() {} }
      return {
        getContext() { return fakeGl },
        addEventListener(type: string, fn: (event: Event) => void) {
          const list = canvasListeners.get(type) ?? []
          list.push(fn)
          canvasListeners.set(type, list)
        },
        removeEventListener(type: string, fn: (event: Event) => void) {
          canvasListeners.set(type, (canvasListeners.get(type) ?? []).filter(item => item !== fn))
        }
      }
    }
  }

  for (const [name, value] of Object.entries({ document: fakeDoc, WebGLRenderingContext: FakeWebGL })) {
    const prior = Object.getOwnPropertyDescriptor(globalThis, name)
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true })
    t.after(() => {
      if (prior) Object.defineProperty(globalThis, name, prior)
      else Reflect.deleteProperty(globalThis, name)
    })
  }

  const controller = new AbortController()
  await assert.rejects(
    createDevice('/api/adv/idle/v1/broken.js', { width: 1200, height: 1800 }, controller.signal),
    /待机驱动不可用/
  )
  assert.equal(loseContextCalls, 1)
  assert.equal((canvasListeners.get('webglcontextlost') ?? []).length, 0)
  assert.equal(frames, 0)
  pending = true
  lost = false
  const loading = createDevice('/api/adv/idle/v1/slow.js', {width:1200, height:1800}, controller.signal)
  assert.equal(frames, 1)
  controller.abort()
  await assert.rejects(loading, /待机驱动不可用/)
  assert.equal(frames, 0)
  assert.equal(loseContextCalls, 2)
})

test('idle pose() 驱动差分并支持可见退场姿态更新，未变化与隐藏退场不误绘', async t => {
  const env = setupEnv(t)
  t.mock.method(globalThis, 'fetch', async (url: string) => psbResponseFor(url))

  const calls: { actor: string; elapsed: number; restore: boolean; aperture: number; pose: BodyPose | undefined }[] = []
  let nextActor = ''
  const session = createIdleSession(1600, () => false, async () => ({
    resize() {},
    destroy() {},
    open() {
      const actor = nextActor
      return {
        finish() {},
        ...noLift,
        canTalk: false,
        silence() {},
        draw(elapsed, _target, _eye, restore, aperture, pose) {
          calls.push({ actor, elapsed, restore, aperture, pose: pose ? { ...pose } : undefined })
        }
      }
    }
  }))

  nextActor = 'vanilla'
  session.preload(['vanilla'])
  await flushAsync()
  nextActor = 'chocola'
  session.preload(['chocola'])
  await flushAsync()

  const stage = session.attach(env.artEl, () => false)
  const vImg = env.makeImage('vanilla') as unknown as HTMLImageElement
  const vLayer = stage.actor('vanilla', vImg, false) as unknown as FakeElement
  env.art.append(vLayer)

  // Initial pose set before sync() is delivered on the first synchronous draw.
  stage.pose('vanilla', { body_UD: 24, body_slant: -8, head_LR: -12 })
  stage.sync()
  assert.equal(calls.length, 1)
  assert.deepEqual(calls[0].pose, { body_UD: 24, body_slant: -8, head_LR: -12 })

  // Clearing pose to undefined / {} triggers synchronous pose update on sync() and clears to undefined.
  stage.pose('vanilla', undefined)
  stage.sync()
  assert.equal(calls.length, 2)
  assert.equal(calls[1].pose, undefined)

  // Setting same empty pose again does not trigger a redundant sync draw.
  stage.pose('vanilla', {})
  stage.sync()
  assert.equal(calls.length, 2)

  // Re-apply lean, then mark vanilla exiting: updating pose while exiting draws once with elapsed=0, restore=false, no rAF spin.
  stage.pose('vanilla', { body_UD: 24, head_UD: 22 })
  stage.sync()
  assert.equal(calls.length, 3)
  assert.equal(stage.actor('vanilla', vImg, true), vLayer)
  // Unchanged pose on exiting actor does not draw.
  stage.pose('vanilla', { body_UD: 24, head_UD: 22 })
  stage.sync()
  assert.equal(calls.length, 3)

  // Changing pose on visible exiting actor (clearing lean while walking out) schedules draw and runs once with elapsed=0.
  stage.pose('vanilla', {})
  assert.equal(env.queue.size, 1)
  env.tick(performance.now() + 30)
  assert.equal(calls.length, 4)
  assert.deepEqual(calls[3], { actor: 'vanilla', elapsed: 0, restore: false, aperture: 0, pose: {} })
  // Exiting-only draw does not spin rAF after clearing dirty state.
  assert.equal(env.queue.size, 0)

  // Hidden exiting actor must never pop in even if pose() is called.
  const cImg = env.makeImage('chocola') as unknown as HTMLImageElement
  const cLayer = stage.actor('chocola', cImg, true) as unknown as FakeElement
  env.art.append(cLayer)
  stage.pose('chocola', { body_UD: 12 })
  stage.sync()
  assert.equal(calls.length, 4)
  assert.equal(cLayer.children[1].hidden, true)
  assert.equal((cImg as unknown as FakeElement).style.visibility, '')

  session.destroy()
})

test('emote pose 通过 staging 差分层写入已知轴、跳过缺失变量、清空归零并与口型表情微跳共存', async t => {
  const variables = ['face_talk', 'face_eye_open', 'move_UD', 'body_UD', 'head_LR', 'body_slant']
  const mainTimelines = ['base_idle', 'joy', lift.timeline]
  const playing = new Set<string>()
  const diffs: [number, string, string, number, number, number][] = []
  const eyeWrites: number[] = []

  class FakeWebGL {
    NO_ERROR = 0; VERTEX_SHADER = 1; FRAGMENT_SHADER = 2; LINK_STATUS = 3; ARRAY_BUFFER = 4
    STATIC_DRAW = 5; FRAMEBUFFER = 6; SCISSOR_TEST = 7; BLEND = 8; STENCIL_TEST = 9; FLOAT = 10
    TEXTURE0 = 11; TEXTURE_2D = 12; TEXTURE_MIN_FILTER = 13; TEXTURE_MAG_FILTER = 14; LINEAR = 15
    TEXTURE_WRAP_S = 16; TEXTURE_WRAP_T = 17; CLAMP_TO_EDGE = 18; TRIANGLES = 19
    drawingBufferWidth = 256; drawingBufferHeight = 384
    isContextLost() { return false }
    getError() { return 0 }
    getExtension() { return { loseContext() {} } }
    createProgram() { return {} }
    createShader() { return {} }
    shaderSource() {}
    compileShader() {}
    attachShader() {}
    deleteShader() {}
    bindAttribLocation() {}
    linkProgram() {}
    getProgramParameter() { return true }
    createBuffer() { return {} }
    bindBuffer() {}
    bufferData() {}
    bindFramebuffer() {}
    viewport() {}
    disable() {}
    useProgram() {}
    enableVertexAttribArray() {}
    vertexAttribPointer() {}
    activeTexture() {}
    bindTexture() {}
    texParameteri() {}
    drawArrays() {}
  }

  const fakeGl = new FakeWebGL()
  const fakeScript = {
    src: '',
    onload: null as (() => void) | null,
    onerror: null as (() => void) | null,
    createDevice() {
      return {
        GL: { init() {}, createContext() { return 1 }, makeContextCurrent() {}, contexts: [undefined, { GLctx: fakeGl }] },
        EmoteDevice_Initialize() {}, EmoteDevice_Finish() {}, EmoteDevice_ChangeFrameBufferSize() {},
        EmoteDevice_SetMaskMode() {}, EmoteDevice_SetProtectTranslucentTextureColor() {}, EmoteDevice_SetMaskRegionClipping() {},
        EmoteDevice_CreateEmoteTexture2() { return 9 }, EmoteDevice_DeleteEmoteTexture2() {},
        EmoteDevice_GetEmoteTexture2Tex() { return {} },
        EmotePlayer_Initialize() { return 21 },
        EmotePlayer_GetCharaProfile() { return 0 },
        EmotePlayer_SetMeshDivisionRatio() {}, EmotePlayer_SetCoord() {}, EmotePlayer_SetScale() {}, EmotePlayer_SetColor() {},
        EmotePlayer_SetVariable(_id: number, key: string, value: number) { if (key === 'face_eye_open') eyeWrites.push(value) },
        EmotePlayer_CountVariables() { return variables.length },
        EmotePlayer_GetVariableLabelAt(_id: number, index: number) { return variables[index] },
        EmotePlayer_SetVariableDiff(...args: [number, string, string, number, number, number]) { diffs.push(args) },
        EmotePlayer_CountMainTimelines() { return mainTimelines.length },
        EmotePlayer_GetMainTimelineLabelAt(_id: number, i: number) { return mainTimelines[i] },
        EmotePlayer_IsTimelinePlaying(_id: number, name: string) { return playing.has(name) ? 1 : 0 },
        EmotePlayer_IsLoopTimeline(_id: number, name: string) { return name === 'blink_loop' ? 1 : 0 },
        EmotePlayer_GetTimelineTotalFrameCount() { return 30 },
        EmotePlayer_PlayTimeline(_id: number, name: string) { playing.add(name) },
        EmotePlayer_StopTimeline(_id: number, name: string) { playing.delete(name) },
        EmotePlayer_Update() {}, EmotePlayer_DrawToTexture2() {}, EmotePlayer_Finish() {}
      }
    },
    remove() {}
  }
  const fakeDoc = {
    body: { append() {} },
    head: { append(node: typeof fakeScript) { queueMicrotask(() => node.onload?.()) } },
    createElement(tag: string) {
      if (tag === 'iframe') return { contentDocument: fakeDoc, remove() {} }
      if (tag === 'script') return fakeScript
      return { width: 0, height: 0, getContext: (k: string) => k === 'webgl' ? fakeGl : null, addEventListener() {}, removeEventListener() {} }
    }
  }
  for (const [name, value] of Object.entries({ document: fakeDoc, WebGLRenderingContext: FakeWebGL })) {
    const prior = Object.getOwnPropertyDescriptor(globalThis, name)
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true })
    t.after(() => {
      if (prior) Object.defineProperty(globalThis, name, prior)
      else Reflect.deleteProperty(globalThis, name)
    })
  }

  const device = await createDevice('/api/adv/idle/v1/chocola.js', { width: 1200, height: 1800 }, new AbortController().signal)
  device.resize(512)
  const target = {
    width: 0, height: 0, hidden: false,
    getContext: (k: string) => k === '2d' ? { globalCompositeOperation: '', drawImage() {} } : null
  } as unknown as HTMLCanvasElement
  const frame: IdleFrame = {
    eyeX: 500, eyeY: 600, scale: 1.2,
    timelines: { lift, main: 'base_idle', waiting: 'blink_loop' },
    expressions: { neutral: 'base_idle', smile: 'joy', surprise: 'joy', sad: 'joy' },
    eyes: { circle_eyes: 30 }
  }
  const player = device.open(validPsb(), frame, target)

  // Apply pose with both present axes (body_UD, head_LR) and missing axes (head_UD, face_eye_UD) + face_talk + expression + comic eye + lift
  assert(player.startLift())
  player.draw(16, 'smile', 'circle_eyes', false, 3, { body_UD: 24, head_LR: -12, head_UD: 22, face_eye_UD: 18 })
  assert.deepEqual(diffs, [
    [21, 'staging', 'body_UD', 24, 0, 0],
    [21, 'staging', 'head_LR', -12, 0, 0],
    [21, 'ADV', 'face_talk', 3, 0, 0]
  ])
  assert.deepEqual(eyeWrites, [30])
  assert(player.lifting && playing.has('joy'))

  // Same pose values on next frame are deduplicated; changing only body_slant writes only body_slant
  diffs.length = 0
  player.draw(16, 'smile', 'circle_eyes', false, 3, { body_UD: 24, head_LR: -12, body_slant: -8 })
  assert.deepEqual(diffs, [[21, 'staging', 'body_slant', -8, 0, 0]])

  // Clearing pose to {} clears only previously driven axes back to 0; face_talk stays independent
  diffs.length = 0
  player.draw(16, 'smile', 'circle_eyes', false, 3, {})
  assert.deepEqual(diffs, [
    [21, 'staging', 'body_UD', 0, 0, 0],
    [21, 'staging', 'body_slant', 0, 0, 0],
    [21, 'staging', 'head_LR', 0, 0, 0]
  ])

  // Setting pose then clearing with undefined also resets driven axes cleanly to 0
  diffs.length = 0
  player.draw(16, 'smile', 'circle_eyes', false, 2, { body_UD: 12 })
  player.draw(16, 'smile', 'circle_eyes', false, 2, undefined)
  assert.deepEqual(diffs, [
    [21, 'staging', 'body_UD', 12, 0, 0],
    [21, 'ADV', 'face_talk', 2, 0, 0],
    [21, 'staging', 'body_UD', 0, 0, 0]
  ])

  player.finish()
  device.destroy()
})
