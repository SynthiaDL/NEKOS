import { idleBottom, installPortraits, maxAnchorY } from '../src/cli/repl/web/frontend/adv/portraits.ts'
import manifestFixture from '../tests/fixtures/config/assets/characters/v1-internal/manifest.json' with {type:'json'}
import { readPortraitManifest } from './adv-portraits.ts'
import assert from 'node:assert/strict'
import test, { type TestContext } from 'node:test'
import { pendingLine, replayPages } from '../src/cli/repl/web/frontend/adv/pages.ts'
import { type Position, createPlayback, pageCue } from '../src/cli/repl/web/frontend/adv/playback.ts'
import type { Direction } from '../src/cli/repl/web/frontend/adv/direction.ts'
import { pageAction, pageText } from '../src/cli/repl/web/frontend/adv/line.ts'
import { mouthAt, plan } from '../src/cli/repl/web/frontend/adv/speech.ts'
import { syncBackgrounds, prepareIdle, prepareStage, releaseImages, renderStage, type StageImages } from '../src/cli/repl/web/frontend/adv/stage.ts'
import { type Page, actorTracks, frameAt, readStory } from '../src/cli/repl/web/frontend/adv/story.ts'
import { createImagePool } from '../src/cli/repl/web/frontend/adv/images.ts'
import type { IdleStage } from '../src/cli/repl/web/frontend/adv/idle.ts'
const noLift = {startLift: () => false, stopLift() {}, lifting: () => false}

const base = 'http://localhost:3000/reader/'
const actor = (id: string, x: number) => ({ id, src: './assets/' + id + '.png', x, focus: true, expression: null })
const page = (id: string, actors: Page['actors']) => ({
  origin: undefined,
  id, actors, turn: 1, player: '向店员招手', text: '早上好。', silent: false,
  motion: 'cut' as const, speaker: '店员', background: './assets/shop.png'
})

function fixture(): { title: string; pages: Page[] } {
  return { title: '回放', pages: [
    page('one', [actor('a', 25), actor('b', 77)]),
    { ...page('two', [actor('b', 53), actor('a', 25)]),
      speaker: null, silent: true, text: '', motion: 'slow' },
    { ...page('three', []), turn: 2, speaker: null, background: null, motion: 'fade' }
  ] }
}

const { portraits: layoutFixture } = readPortraitManifest(manifestFixture)
installPortraits(layoutFixture)

test('翻页提示区分同回合、跨回合和全部历史末页，独立预览保留结束语', () => {
  const { pages } = fixture()
  const cues = pages.map((page, index) => ({
    page, index, total: pages.length, boundary: pages[index + 1]?.turn !== page.turn,
  }))
  assert.deepEqual(cues.map(position => pageCue(position, '本回合结束')), ['下一页', '下一回合', '本回合结束'])
  assert.equal(pageCue(cues[1], '请稍候'), '下一回合')
  assert.equal(pageCue(cues[2], '请稍候'), '请稍候')
  assert.equal(pageCue(cues[2], '完'), '完')
})

test('正常输入复制到独立的回放状态，空镜和静默允许无立绘或无对白', () => {
  const input = fixture()
  const { pages } = readStory(input, base)
  input.pages[0].actors[0].x = 89
  assert.equal(pages[0].actors[0].x, 25)
  assert.equal(pages[0].background, base + 'assets/shop.png')
  assert.equal(pages[1].text, '')
  assert.equal(pages[2].background, null)
  assert.deepEqual(pages[2].actors, [])
})

test('入场、靠近、跳过与退场依据演员 ID 和前后页的目标坐标', () => {
  const [open, close, empty] = readStory(fixture(), base).pages
  for (const track of actorTracks(empty, open)) {
    assert.equal(frameAt(track, 0).opacity, 0)
    assert.equal(frameAt(track, 1).opacity, 1)
  }
  const [moving, still] = actorTracks(open, close)
  assert.equal(moving.actor.id, 'b')
  assert.deepEqual(frameAt(moving, 0), { x: 77, opacity: 1 })
  assert.deepEqual(frameAt(moving, .5), { x: 65, opacity: 1 })
  assert.deepEqual(frameAt(moving, 1), { x: 53, opacity: 1 })
  assert.deepEqual(frameAt(moving, 4), frameAt(moving, 1))
  assert.deepEqual(frameAt(still, .5), { x: 25, opacity: 1 })
  const exit = actorTracks(close, empty).find(t => t.actor.id === 'b')
  assert(exit)
  assert.deepEqual(frameAt(exit, 0), frameAt(moving, 1))
  assert.deepEqual(frameAt(exit, 1), { x: 53, opacity: 0 })
})

test('拒绝跨源图片、重复 ID、越界坐标和非静默空文', () => {
  const invalid: [(pages: Page[]) => void, string][] = [
    [p => Reflect.set(p[0], 'background', '//other.invalid/photo.png'), 'src'],
    [p => p[0].actors[0].src = 'data:text/html,hello', 'src'],
    [p => Reflect.set(p[0], 'id', 'three'), 'id'],
    [p => p[0].actors[1].id = 'a', 'actor.id'],
    [p => p[0].actors[0].x = -1, 'actor.x'],
    [p => p[0].actors[0].x = 100.1, 'actor.x'],
    [p => p[0].actors[0].x = NaN, 'actor.x'],
    [p => Reflect.set(p[0], 'motion', 'spin'), 'motion'],
    [p => Reflect.set(p[0], 'origin', 'computed'), 'origin'],
    [p => Reflect.set(p[0], 'text', ' '), 'text'],
    [p => Reflect.set(p[0], 'turn', 1.1), 'turn']
  ]
  for (const [change,field] of invalid) {
    const story = fixture()
    change(story.pages)
    assert.throws(() => readStory(story, base),
      error => error instanceof TypeError && error.message.endsWith(' ' + field))
  }
})

function fakeStage(t: TestContext) {
  const created: FakeImage[] = []
  class FakeImage {
    constructor() { created.push(this) }
    src = ''
    className = ''
    hidden = false
    decoded = Promise.withResolvers<void>()
    requests = 0
    dataset: Record<string,string> = {}
    style = { translate:'', opacity:'', setProperty(name:string, value:string) { Reflect.set(this,name,value) } }
    classList = { contains: (key:string) => this.className.split(' ').includes(key) }
    get previousElementSibling(): FakeImage | undefined { return art.children[art.children.indexOf(this)-1] }
    get parentElement(): unknown { return art.children.includes(this) ? art : null }
    decode() {
      this.requests++
      this.decoded = Promise.withResolvers<void>()
      return this.decoded.promise
    }
    removeAttribute(key: string) {
      assert.equal(key, 'src')
      this.src = ''
      this.decoded.reject(new Error('cancelled'))
    }
    async load() { this.decoded.resolve() }
    async fail() { this.decoded.reject(new Error('decode failed')) }
    remove() { art.children = art.children.filter(el => el !== this) }
  }
  const art = {
    children: [] as FakeImage[],
    replaceChildren(fragment: {nodes: FakeImage[]}) { this.children = fragment.nodes }
  }
  const globals = {
    Image: FakeImage,
    document: {
      baseURI: base,
      createDocumentFragment: () => ({ nodes: [] as FakeImage[], append(el: FakeImage) { this.nodes.push(el) } }),
      createTextNode: () => ({text:'', appendData(s:string) { this.text += s }})
    },
    requestAnimationFrame: () => 1,
    cancelAnimationFrame: () => {}
  }
  for (const [name,value] of Object.entries(globals)) {
    const prior = Object.getOwnPropertyDescriptor(globalThis,name)
    Object.defineProperty(globalThis,name,{value,configurable:true,writable:true})
    t.after(() => {
      if (prior) Object.defineProperty(globalThis,name,prior)
      else Reflect.deleteProperty(globalThis,name)
    })
  }
  const preload: StageImages = { upcoming: new Map() }
  return { created, art, element: art as unknown as HTMLElement, preload,
    pending: (src: string) => preload.upcoming.get(src) as unknown as FakeImage | undefined }
}

test('旧分镜换人发言不改变立绘外观，微跳只作用于指定角色并归位', t => {
  const { art, element } = fakeStage(t)
  const shot = (id: string, focus: boolean, cue: Page['cue']): Page => ({
    ...page(id, [{...actor('chocola', 30), focus}, {...actor('vanilla', 70), focus: !focus}]),
    camera: 'normal', cue
  })
  const a = shot('first', true, 'hold'), b = shot('next', false, 'hold')
  const paint = (from:Page,to:Page) => renderStage(element, from, to, { upcoming: new Map() })
  const visible = () => art.children.filter(el => el.dataset.actor)
  const styles = () => visible().map(el => ({ ...el.style, ...el.dataset, count:el.dataset.count, camera:el.dataset.camera }))
  paint(a,a)(1)
  const initial = styles()
  paint(a,b)(1)
  assert.deepEqual(styles(), initial)
  assert.ok(visible().every(el => !('focus' in el.dataset) && el.style.opacity === '1'))
  for (const target of [0, 1]) {
    const move = paint(b,{...shot('lift',target === 0,'cut'), action:'lift'})
    move(.5)
    assert.equal(visible()[target].style.translate, '0cqw -0.82cqh')
    assert.equal(visible()[1-target].style.translate, '')
    move(1)
    assert.deepEqual(styles(), initial)
  }
  const crowded: Page = {
    ...page('gather', ['chocola','vanilla','azuki','maple','cinnamon','coconut','shigure','fraise']
      .map((id,i) => ({...actor(id, 8+i*12), focus:i===2}))),
    camera:'group', cue:'cut', action:null
  }
  paint(a,crowded)(1)
  const group = styles()
  assert.ok(group.every(el => el.count === '8' && el.camera === 'group'))
  const jump = paint(crowded,{...crowded,action:'lift'})
  jump(.5)
  assert.equal(visible()[2].style.translate,'0cqw -0.82cqh')
  jump(1)
  assert.deepEqual(styles(),group)
  paint(crowded,{...a,cue:'cut', action:null})(1)
  assert.deepEqual(styles(),initial)
})

test('同页入场和微动作叠加，切镜直接到位，离镜人物不再做动作', t => {
  const { art, element } = fakeStage(t)
  const start: Page = {...page('empty', []), camera:'empty', cue:'cut', action:null}
  const incoming: Page = {...page('join',[actor('chocola',50)]), camera:'normal', cue:'enter', action:'lift'}
  const paint = (from:Page,to:Page) => renderStage(element,from,to,{ upcoming:new Map() })
  const visible = () => art.children.filter(el=>el.dataset.actor)
  const enter = paint(start,incoming)
  enter(.5)
  assert.equal(visible()[0].style.opacity,'0.5')
  assert.match(visible()[0].style.translate,/^[1-9][\d.]*cqw -0\.82cqh$/)
  enter(1)
  assert.equal(visible()[0].style.translate,'')
  const next:Page = {...page('switch',[actor('vanilla',50)]), camera:'normal',cue:'cut',action:'lift'}
  const cut = paint(incoming,next)
  cut(.5)
  assert.deepEqual(visible().map(el=>el.dataset.actor),['vanilla'])
  assert.equal(visible()[0].style.opacity,'1')
  assert.ok(visible()[0].style.translate)
  cut(1)
  assert.equal(visible()[0].style.translate,'')
  const pair: Page = {
    ...page('pair', [actor('chocola', 30), actor('vanilla', 70)]),
    camera: 'normal', cue: 'cut', action: null
  }
  const leaving: Page = {
    ...page('leave', [{...actor('vanilla', 50), focus: true}]),
    camera: 'normal', cue: 'exit', action: 'lift'
  }
  const exit = paint(pair, leaving)
  exit(.5)
  assert.deepEqual(visible().map(el => el.dataset.actor), ['chocola', 'vanilla'])
  assert.equal(visible()[0].style.opacity, '0.5')
  assert.match(visible()[0].style.translate, /^-(?:\d+\.\d+|[1-9]\d*)cqw 0cqh$/)
  assert.equal(visible()[1].style.opacity, '1')
  assert.equal(visible()[1].style.translate, '0cqw -0.82cqh')
  exit(1)
  assert.deepEqual(visible().map(el => el.dataset.actor), ['vanilla'])
  assert.equal(visible()[0].style.translate, '')
})

test('首页带微动作时保留动作时长，无动作或减少动态效果则直接落位', t => {
  const { art, element } = fakeStage(t)
  const visible = () => art.children.filter(el => el.dataset.actor)
  let tick!: FrameRequestCallback
  globalThis.requestAnimationFrame = callback => { tick = callback; return 1 }
  t.mock.method(performance, 'now', () => 0)
  const run = (cue: 'cut' | 'enter', action: 'lift' | null, reduced: boolean) => {
    const words = { clientHeight: 80, scrollHeight: 80, scrollTop: 0, firstChild: { text: '' },
      replaceChildren(child: { text: string }) { this.firstChild = child } }
    const done: boolean[] = []
    const rows = replayPages({ turns: [{
      turn: 1, input: '', body: '巧克力：*笑*早。',
      direction: [{ camera: 'normal', cue, action, actors: [{ id: 'chocola', x: 50, focus: true, expression: null }] }]
    }] })
    const { pages } = readStory({ title: '首页动作', pages: rows }, base)
    const reader = createPlayback('首页动作', pages, {
      words: words as unknown as HTMLElement, art: element,
      speed: () => 'instant', reduced: () => reduced, paused: () => false, visible: () => true,
      showText() {}, onPage() {}, onAuto() {}, onComplete(value) { done.push(value) }, onOverflow() {}
    })
    reader.start(0)
    return { reader, done }
  }

  const animated = run('cut', 'lift', false)
  assert.deepEqual(animated.done, [false])
  tick(200)
  assert.equal(visible()[0].style.translate, '0cqw -0.82cqh')
  assert.deepEqual(animated.done, [false])
  tick(400)
  assert.equal(visible()[0].style.translate, '')
  assert.deepEqual(animated.done, [false, true])
  animated.reader.destroy()

  for (const [cue, action, reduced] of [['enter', null, false], ['cut', 'lift', true]] as const) {
    const instant = run(cue, action, reduced)
    assert.deepEqual(instant.done, [true])
    assert.equal(visible()[0].style.translate, '')
    instant.reader.destroy()
  }
})

test('预载命中和同图翻页复用节点，慢图不会覆盖已切换的页面', async t => {
  const { art, element, preload } = fakeStage(t)
  const a = page('a', [])
  renderStage(element, a, a, preload)(1)
  const background = art.children[0]
  await background.load()
  renderStage(element, a, a, preload)(1)
  assert.deepEqual(art.children, [background])
  assert.equal(art.children[0], background)

  const b = { ...a, background: '/late.png', motion: 'fade' as const }
  renderStage(element, a, b, preload)(1)
  const late = art.children[1]
  assert.equal(art.children[0], background)
  assert.ok(late.hidden)
  const c = { ...a, background: '/new.png' }
  renderStage(element, b, c, preload)(1)
  assert.equal(art.children[0], background)
  const current = art.children[1]
  await current.load()
  await late.load()
  assert.deepEqual(art.children, [current])
  assert.equal(current.hidden, false)

  assert.equal(preload.lastPublic, background)
  renderStage(element, c, a, preload)(1)
  assert.equal(art.children[0], background)
  assert.equal(preload.lastPublic, current)
  renderStage(element, a, b, preload)(1)
  await art.children[1].fail()
  assert.equal(art.children.length, 1)
  assert.ok(art.children[0].hidden)
  renderStage(element, b, { ...a, background: null }, preload)(1)
  assert.equal(art.children.length, 0)

  const privatePage = { ...a, background: '/api/adv/0193210b-abcd-7001-8000-000000000001' }
  renderStage(element, a, privatePage, preload)(1)
  await art.children[0].load()
  renderStage(element, privatePage, b, preload)(1)
  assert.equal(art.children.length, 1)
  assert.ok(art.children[0].hidden)
  assert.equal(art.children[0].src, b.background)
})

test('跨过同景对白只预载下一张背景，沿用在途解码，换景后回看无需再加载', async t => {
  const { art, element, preload, pending } = fakeStage(t)
  const pages = ['a','a','a','b','b','c','d'].map((name, i) =>
    ({ ...page(String(i), []), background: '/' + name + '.png' }))
  const show = (index: number) => prepareStage(element, pages, index, preload)(1)
  show(0)
  const a = art.children[0]
  await a.load()
  const b = pending('/b.png')
  assert.ok(b)
  assert.deepEqual([...preload.upcoming.keys()], ['/b.png'])
  show(1)
  assert.equal(pending('/b.png'), b)
  await b.load()
  show(2)
  show(3)
  assert.deepEqual(art.children, [b])
  assert.equal(b.hidden, false)
  assert.equal(preload.lastPublic, a)
  const c = pending('/c.png')
  assert.ok(c)
  show(4)
  assert.equal(pending('/c.png'), c)
  show(5)
  assert.deepEqual(art.children, [b, c])
  assert.equal(c.hidden, true)
  assert.equal(preload.lastPublic, b)
  await c.load()
  assert.deepEqual(art.children, [c])
  show(4)
  assert.equal(art.children[0], b)
  show(5)
  assert.equal(art.children[0], c)
})

test('从历史中间连续回翻，前后各预载一景，同景复用且不保留离开范围的图片', async t => {
  const { art, element, preload, pending } = fakeStage(t)
  const pages = ['a','b','b','b','c','c','c','d','e'].map((name, i) =>
    ({ ...page(String(i), []), background: '/' + name + '.png' }))
  const show = (index: number) => prepareStage(element, pages, index, preload)(1)
  show(5)
  const c = art.children[0]
  await c.load()
  assert.deepEqual(new Set(preload.upcoming.keys()), new Set(['/b.png', '/d.png']))
  const b = pending('/b.png')!
  const d = pending('/d.png')!
  show(4)
  assert.equal(pending('/b.png'), b)
  assert.equal(pending('/d.png'), d)
  await b.load()
  show(3)
  assert.equal(art.children[0], b)
  assert.equal(preload.lastPublic, c)
  assert.deepEqual([...preload.upcoming.keys()], ['/a.png'])
  const a = pending('/a.png')!
  show(2)
  show(1)
  await a.load()
  show(0)
  await d.load()
  assert.equal(art.children.length, 1)
  assert.equal(art.children[0], a)
  assert.equal(a.hidden, false)
  show(1)
  assert.equal(art.children[0], b)
})

test('前后预载范围对称且有界，跳过空页，相同地址只解码一次', t => {
  const { element, preload, pending } = fakeStage(t)
  const pages = ['/a.png', null, null, null, null, '/c.png', null, null, null, null, '/a.png']
    .map((background, i) => ({ ...page(String(i), []), background }))
  prepareStage(element, pages, 5, preload)(1)
  assert.equal(preload.upcoming.size, 0)
  pages[1].background = pages[9].background = '/b.png'
  prepareStage(element, pages, 5, preload)(1)
  assert.deepEqual([...preload.upcoming.keys()], ['/b.png'])
  assert.ok(pending('/b.png'))
})

test('来回切景复用淡出层，失败的预载到页重试，私有图离场后重新预载', async t => {
  const { art, element, preload, pending } = fakeStage(t)
  const privateSrc = '/api/adv/0193210b-abcd-7001-8000-000000000001'
  const pages = ['/a.png','/b.png','/a.png',privateSrc,'/c.png'].map((background, i) =>
    ({ ...page(String(i), []), background, motion: 'fade' as const }))
  const show = (index: number) => prepareStage(element, pages, index, preload)
  show(0)(1)
  const a = art.children[0]
  await a.load()
  await pending('/b.png')!.load()
  const fade = show(1)
  fade(.5)
  assert.equal(art.children[0], a)
  assert.equal(preload.lastPublic, a)
  assert.equal(pending('/a.png'), undefined)
  fade(1)
  show(2)(1)
  assert.equal(art.children[0], a)
  const failed = pending(privateSrc)!
  await failed.fail()
  show(3)(1)
  const privateImage = art.children[0]
  assert.notEqual(privateImage, failed)
  assert.equal(art.children.length, 1)
  await privateImage.load()
  show(4)(1)
  assert.equal(art.children.length, 1)
  assert.equal(art.children[0].src, '/c.png')
  const returning = pending(privateSrc)
  assert.ok(returning)
  assert.notEqual(returning, privateImage)
  assert.notEqual(preload.lastPublic, privateImage)
  await returning.load()
  show(3)(1)
  assert.equal(art.children[0], returning)
  assert.equal(returning.hidden, false)
})


test('预测图预载不换景，重连不重复，预测转为到达后保留至该页实际显示', async t => {
  const { element, art, preload, created } = fakeStage(t)
  preload.pool = createImagePool(false,{backgrounds:[], portraits:false})
  const src = '/api/adv/0193210b-abcd-7001-8000-000000000002'
  const url = new URL(src,base).href
  const pages = [page('home', [])]
  prepareStage(element,pages,0,preload)(1)
  const home = art.children[0]
  await home.load()
  const ready = {readyBackgrounds:[{src,predicted:true}],pendingBackgrounds:[]}
  syncBackgrounds(element,preload,ready)
  const forecast = created.find(el=>el.src===url)!
  assert.ok(forecast)
  await forecast.load()
  syncBackgrounds(element,preload,ready)
  assert.equal(created.filter(el=>el.src===url).length,1)
  pages.push({...page('later', []),background:url})
  prepareStage(element,pages,0,preload)(1)
  syncBackgrounds(element,preload,{readyBackgrounds:[{src,predicted:false}],pendingBackgrounds:[]})
  assert.deepEqual(art.children,[home])
  prepareStage(element,pages,1,preload)(1)
  assert.deepEqual(art.children,[forecast])
  assert.equal(forecast.requests,1)
  assert.equal(forecast.hidden,false)
})

test('桌面后台解码全部就绪私图，切档清除私图并复用内置背景', async t => {
  const { created, element, preload } = fakeStage(t)
  const pool = createImagePool(false,{backgrounds:['/adv/home.png'],portraits:false})
  preload.pool = pool
  pool.select('one')
  pool.preload()
  const home = created[0]
  await home.load()
  await Promise.resolve()
  const rows = Array.from({length: 7}, (_,i) => ({
    src: '/api/adv/0193210b-abcd-7001-8000-00000000000' + i, predicted: i > 1
  }))
  syncBackgrounds(element,preload,{readyBackgrounds:rows,pendingBackgrounds:[]})
  assert.equal(created.length,3)
  for (let i=1;i<7;i++) {
    await created[i].load()
    await Promise.resolve()
  }
  assert.equal(created.length,8)
  syncBackgrounds(element,preload,{readyBackgrounds:rows,pendingBackgrounds:[]})
  assert.equal(created.length,8)
  const url = created[1].src
  assert.equal(pool.get(url),created[1])
  pool.select('two')
  assert.equal(created[7].src,'')
  assert.equal(pool.get(home.src),home)
  assert.notEqual(pool.get(url),created[1])
  pool.destroy()
})

test('手机只下载压缩图，实际用时解码，复用同一下载，切档取消私图', async t => {
  const {created} = fakeStage(t)
  const requests:AbortSignal[]=[]
  t.mock.method(globalThis,'fetch',async (_url:string, init:RequestInit) => {
    requests.push(init.signal!)
    return new Response('png',{headers:{'Content-Type':'image/png'}})
  })
  const pool = createImagePool(true,{backgrounds:['/adv/home.png'],portraits:false})
  pool.select('one')
  pool.preload()
  const src = new URL('/adv/home.png',base).href
  const privateUrl = new URL('/api/adv/0193210b-abcd-7001-8000-000000000001',base).href
  pool.ready(new Set([privateUrl]),new Set())
  await new Promise(done=>setImmediate(done))
  assert.equal(requests.length,2)
  assert.equal(created.length,0)
  const actor = pool.get(src)
  await new Promise(done=>setImmediate(done))
  assert.match(actor.src,/^blob:/)
  assert.equal(created[0].requests,1)
  await created[0].load()
  pool.select('two')
  assert(!requests[0].aborted && requests[1].aborted)
  pool.get(src)
  assert.equal(requests.length,2)
  pool.destroy()
  assert(requests[0].aborted)
})

test('手机保留在场与最近背景的 blob 地址并在离场或卸载时撤销，重试解码失败清除缓存', async t => {
  const { created, element, art, preload } = fakeStage(t)
  const activeUrls = new Set<string>()
  let seq = 0
  t.mock.method(URL, 'createObjectURL', () => {
    const url = 'blob:https://localhost/' + (++seq)
    activeUrls.add(url)
    return url
  })
  t.mock.method(URL, 'revokeObjectURL', (url: string) => {
    activeUrls.delete(url)
  })
  let fetchCount = 0
  t.mock.method(globalThis, 'fetch', async () => {
    fetchCount++
    return new Response('png', {headers: {'Content-Type': 'image/png'}})
  })
  const pool = createImagePool(true, {backgrounds: ['/adv/home.png', '/adv/shop.png', '/adv/cafe.png'], portraits: false})
  preload.pool = pool
  pool.select('save-1')

  const p0 = {...page('home', []), background: new URL('/adv/home.png', base).href}
  const p1 = {...page('shop', []), background: new URL('/adv/shop.png', base).href}
  const p2 = {...page('cafe', []), background: new URL('/adv/cafe.png', base).href}
  renderStage(element, p0, p0, preload)(1)
  await new Promise(done => setImmediate(done))
  const homeEl = art.children[0]
  await homeEl.load()
  await new Promise(done => setImmediate(done))
  assert.equal(homeEl.hidden, false)
  assert.equal(activeUrls.size, 1)
  assert(activeUrls.has(homeEl.src))

  // Switch home -> shop: home stays valid in lastPublic for fast back-flip.
  renderStage(element, p0, p1, preload)(1)
  await new Promise(done => setImmediate(done))
  const shopEl = art.children[1]
  await shopEl.load()
  await new Promise(done => setImmediate(done))
  assert.equal(shopEl.hidden, false)
  assert.equal(activeUrls.size, 2)
  assert(activeUrls.has(homeEl.src) && activeUrls.has(shopEl.src))

  // Back-flip shop -> home reuses homeEl with its still-valid blob URL.
  renderStage(element, p1, p0, preload)(1)
  assert.equal(art.children[0], homeEl)
  assert(activeUrls.has(homeEl.src) && activeUrls.has(shopEl.src))
  renderStage(element, p0, p1, preload)(1)
  assert.equal(art.children[0], shopEl)

  // Switch shop -> cafe: home leaves lastPublic and its blob URL is revoked.
  renderStage(element, p1, p2, preload)(1)
  await new Promise(done => setImmediate(done))
  const cafeEl = art.children[1]
  await cafeEl.load()
  await new Promise(done => setImmediate(done))
  assert(!activeUrls.has(homeEl.src))
  assert(activeUrls.has(shopEl.src) && activeUrls.has(cafeEl.src))

  // Destroying playback revokes all active stage + lastPublic blob URLs.
  releaseImages(preload, element)
  assert.equal(activeUrls.size, 0)

  // Retry decode failure on mobile must evict the cached blob so next get re-fetches.
  const priv = '/api/adv/0193210b-abcd-7001-8000-000000000099'
  const privUrl = new URL(priv, base).href
  const pPriv = {...page('priv', []), background: privUrl}
  fetchCount = 0
  renderStage(element, pPriv, pPriv, preload)(1)
  await new Promise(done => setImmediate(done))
  const privEl = created.at(-1)!
  assert.equal(fetchCount, 1)
  await privEl.fail()
  await new Promise(done => setImmediate(done))
  assert.equal(activeUrls.size, 0)
  // Retry fails decoding too -> cached blob must still be evicted.
  syncBackgrounds(element, preload, {readyBackgrounds:[{src: priv, predicted: false}],pendingBackgrounds:[]})
  await new Promise(done => setImmediate(done))
  assert.equal(fetchCount, 2)
  await privEl.fail()
  await new Promise(done => setImmediate(done))
  assert.equal(activeUrls.size, 0)
  // A subsequent replay/get must trigger a fresh fetch (fetchCount === 3).
  renderStage(element, pPriv, pPriv, preload)(1)
  await new Promise(done => setImmediate(done))
  assert.equal(fetchCount, 3)
  releaseImages(preload, element)
  pool.destroy()
})

for (const mobile of [false,true]) {
  test((mobile?'手机':'桌面')+'等待出图时翻页和重播不下载，失败退出等待，重试就绪原位只下载一次', async t => {
    const {element,art,preload,created}=fakeStage(t)
    const src='/api/adv/0193210b-abcd-7001-8000-000000000003'
    const url=new URL(src,base).href
    const current={...page('current',[]),background:url}
    const home={...page('home',[]),background:null}
    let downloads=0
    t.mock.method(globalThis,'fetch',async (path:string)=>{
      assert.equal(path,url)
      downloads++
      return new Response('png',{headers:{'Content-Type':'image/png'}})
    })
    preload.pool=createImagePool(mobile,{backgrounds:[],portraits:false})
    const pending={readyBackgrounds:[],pendingBackgrounds:[src]}
    const ready={readyBackgrounds:[{src,predicted:false}],pendingBackgrounds:[]}
    syncBackgrounds(element,preload,pending)
    renderStage(element,current,current,preload)(1)
    const first=art.children[0]
    renderStage(element,current,home,preload)(1)
    renderStage(element,home,current,preload)(1)
    const bg=art.children[0]
    assert.notEqual(first,bg)
    renderStage(element,current,current,preload)(1)
    syncBackgrounds(element,preload,pending)
    assert.equal(art.children[0],bg)
    assert.ok(bg.hidden && !bg.dataset.failed && !bg.src)
    syncBackgrounds(element,preload,{readyBackgrounds:[],pendingBackgrounds:[]})
    assert.equal(bg.dataset.failed,'yes')
    syncBackgrounds(element,preload,pending)
    assert.equal(bg.dataset.failed,undefined)
    assert.equal(downloads,0)
    assert.ok(created.every(el=>!el.requests))
    syncBackgrounds(element,preload,ready)
    syncBackgrounds(element,preload,ready)
    await new Promise(done=>setImmediate(done))
    assert.equal(bg.requests,1)
    assert.equal(first.requests,0)
    await bg.load()
    await new Promise(done=>setImmediate(done))
    syncBackgrounds(element,preload,ready)
    assert.equal(art.children[0],bg)
    assert.equal(bg.hidden,false)
    assert.equal(bg.requests,1)
    assert.equal(downloads,mobile?1:0)
    releaseImages(preload,element)
    preload.pool.destroy()
  })
}

test('离开等待页后收到就绪只预载，返回时接管同一在途请求', async t=>{
  const {element,art,preload,created}=fakeStage(t)
  const src='/api/adv/0193210b-abcd-7001-8000-000000000003'
  const current={...page('current',[]),background:new URL(src,base).href}
  const home={...page('home',[]),background:null}
  preload.pool=createImagePool(false,{backgrounds:[],portraits:false})
  syncBackgrounds(element,preload,{readyBackgrounds:[],pendingBackgrounds:[src]})
  renderStage(element,current,current,preload)(1)
  const placeholder=art.children[0]
  renderStage(element,current,home,preload)(1)
  syncBackgrounds(element,preload,{readyBackgrounds:[{src,predicted:false}],pendingBackgrounds:[]})
  assert.equal(art.children.length,0)
  assert.equal(placeholder.requests,0)
  const loading=created.at(-1)!
  renderStage(element,home,current,preload)(1)
  assert.equal(art.children[0],loading)
  await loading.load()
  assert.equal(loading.requests,1)
  assert.equal(loading.hidden,false)
})

for (const mobile of [false,true]) {
  test((mobile?'手机':'桌面')+'在途直连失败晚于就绪推送时仅补载一次，已翻离节点不重放', async t => {
    const {element,art,preload}=fakeStage(t)
    const src1='/api/adv/0193210b-abcd-7001-8000-000000000011'
    const src2='/api/adv/0193210b-abcd-7001-8000-000000000012'
    const url1=new URL(src1,base).href
    const url2=new URL(src2,base).href
    const p1={...page('p1',[]),background:url1}
    const p2={...page('p2',[]),background:url2}
    const blank={...page('blank',[]),background:null}
    const activeUrls=new Set<string>()
    let seq=0
    t.mock.method(URL,'createObjectURL',()=>{
      const u='blob:https://localhost/'+(++seq)
      activeUrls.add(u)
      return u
    })
    t.mock.method(URL,'revokeObjectURL',(u:string)=>{ activeUrls.delete(u) })
    const gates=new Map<string, ReturnType<typeof Promise.withResolvers<Response>>>()
    const fetches=new Map<string, number>()
    t.mock.method(globalThis,'fetch',async (path:string)=>{
      const count=(fetches.get(path)??0)+1
      fetches.set(path,count)
      if (count===1) {
        const gate=Promise.withResolvers<Response>()
        gates.set(path,gate)
        return gate.promise
      }
      return new Response('png',{headers:{'Content-Type':'image/png'}})
    })
    preload.pool=createImagePool(mobile,{backgrounds:[],portraits:false})

    // First direct GET starts before SSE delivers ready; duplicate ready does not double-retry.
    renderStage(element,p1,p1,preload)(1)
    const bg1=art.children[0]
    const ready1={readyBackgrounds:[{src:src1,predicted:false}],pendingBackgrounds:[]}
    syncBackgrounds(element,preload,ready1)
    syncBackgrounds(element,preload,ready1)
    if (mobile) gates.get(url1)!.resolve(new Response('missing',{status:404}))
    else await bg1.fail()
    await new Promise(done=>setImmediate(done))
    assert.equal(bg1.requests,mobile?1:2)
    await bg1.load()
    await new Promise(done=>setImmediate(done))
    assert.equal(bg1.hidden,false)
    assert.equal(bg1.dataset.failed,undefined)
    assert.equal(fetches.get(url1)??0,mobile?2:0)

    // Flipping away before the in-flight GET fails must not reload the detached node.
    renderStage(element,p1,p2,preload)(1)
    const bg2=art.children[0]
    syncBackgrounds(element,preload,{readyBackgrounds:[{src:src1,predicted:false},{src:src2,predicted:false}],pendingBackgrounds:[]})
    renderStage(element,p2,blank,preload)(1)
    if (mobile) gates.get(url2)!.resolve(new Response('missing',{status:404}))
    else await bg2.fail()
    await new Promise(done=>setImmediate(done))
    assert.equal(bg2.requests,mobile?0:1)
    assert.equal(fetches.get(url2)??0,mobile?1:0)
    releaseImages(preload,element)
    assert.equal(activeUrls.size,0)
    preload.pool.destroy()
  })

  test((mobile?'手机':'桌面')+'在途直连遇排队不留失败标记，重叠重下时旧失败不覆盖新载荷或撤销新 blob', async t => {
    const {element,art,preload}=fakeStage(t)
    const src1='/api/adv/0193210b-abcd-7001-8000-000000000021'
    const src2='/api/adv/0193210b-abcd-7001-8000-000000000022'
    const url1=new URL(src1,base).href
    const url2=new URL(src2,base).href
    const p1={...page('p1',[]),background:url1}
    const p2={...page('p2',[]),background:url2}
    const activeUrls=new Set<string>()
    let seq=0
    t.mock.method(URL,'createObjectURL',()=>{
      const u='blob:https://localhost/'+(++seq)
      activeUrls.add(u)
      return u
    })
    t.mock.method(URL,'revokeObjectURL',(u:string)=>{ activeUrls.delete(u) })
    let failFirstFetch=true
    const firstGate=Promise.withResolvers<Response>()
    t.mock.method(globalThis,'fetch',async (path:string)=>{
      if (path===url1 && failFirstFetch) {
        failFirstFetch=false
        return firstGate.promise
      }
      return new Response('png',{headers:{'Content-Type':'image/png'}})
    })
    preload.pool=createImagePool(mobile,{backgrounds:[],portraits:false})

    // In-flight direct GET fails after pending arrives -> stays pending without dataset.failed.
    renderStage(element,p1,p1,preload)(1)
    const bg1=art.children[0]
    syncBackgrounds(element,preload,{readyBackgrounds:[],pendingBackgrounds:[src1]})
    if (mobile) firstGate.resolve(new Response('missing',{status:404}))
    else await bg1.fail()
    await new Promise(done=>setImmediate(done))
    assert.equal(bg1.hidden,true)
    assert.equal(bg1.dataset.failed,undefined)
    syncBackgrounds(element,preload,{readyBackgrounds:[{src:src1,predicted:false}],pendingBackgrounds:[]})
    await new Promise(done=>setImmediate(done))
    await bg1.load()
    await new Promise(done=>setImmediate(done))
    assert.equal(bg1.hidden,false)
    assert.equal(bg1.dataset.failed,undefined)

    // Overlapping decode: stale rejection from attempt 1 must not clobber attempt 2 or revoke its blob URL.
    renderStage(element,p1,p2,preload)(1)
    const bg2=art.children[0]
    await new Promise(done=>setImmediate(done))
    assert.equal(bg2.requests,1)
    const staleDecode=bg2.decoded
    const firstBlob=bg2.src
    syncBackgrounds(element,preload,{readyBackgrounds:[{src:src1,predicted:false}],pendingBackgrounds:[src2]})
    syncBackgrounds(element,preload,{readyBackgrounds:[{src:src1,predicted:false},{src:src2,predicted:false}],pendingBackgrounds:[]})
    await new Promise(done=>setImmediate(done))
    assert.equal(bg2.requests,2)
    const currentBlob=bg2.src
    if (mobile) {
      assert.notEqual(currentBlob,firstBlob)
      assert(!activeUrls.has(firstBlob))
      assert(activeUrls.has(currentBlob))
    }
    staleDecode.reject(new Error('stale decode failed'))
    await new Promise(done=>setImmediate(done))
    assert.equal(bg2.dataset.failed,undefined)
    if (mobile) assert(activeUrls.has(currentBlob))
    await bg2.load()
    await new Promise(done=>setImmediate(done))
    assert.equal(bg2.hidden,false)
    assert.equal(bg2.dataset.failed,undefined)
    if (mobile) assert(activeUrls.has(currentBlob))
    releaseImages(preload,element)
    assert.equal(activeUrls.size,0)
    preload.pool.destroy()
  })
}

test('Web 客户端仅对有明确语法的台词提取说话人，动作和跨行旁白保留原文', () => {
  const story = {
    opening: '### 开场\n\n[第一段。\n\n第二段。]',
    openingBackground: '/adv/open.png',
    turns: [
      { turn: 1, input: '要关门吗？', body: '店员：*放下杯子*等等。*回头*再看看。\n\n[门铃响了。]' },
      { turn: 2, input: '', body: '时间：晚上九点。\n\n<img src=x onerror=alert(1)>', backgrounds: ['/adv/room.png', '/adv/room.png'] }
    ]
  }
  const rows = replayPages(story)
  assert.deepEqual(rows.map(p => [p.id, p.speaker, p.text]), [
    ['0-0', null, '### 开场'], ['0-1', null, '[第一段。\n\n第二段。]'],
    ['1-input-0', null, '要关门吗？'],
    ['1-0', '店员', '*放下杯子*等等。*回头*再看看。'], ['1-1', null, '[门铃响了。]'],
    ['2-0', null, '时间：晚上九点。'], ['2-1', null, '<img src=x onerror=alert(1)>']
  ])
  assert.ok(rows.every(row => row.player === ''))
  assert.deepEqual(rows.map(p => p.background), [
    '/adv/open.png', '/adv/open.png', null, null, null, '/adv/room.png', '/adv/room.png'
  ])
  assert.ok(rows.every(p => !p.silent && p.actors.length === 0))
  assert.equal(readStory({ title: '单元测试', pages: rows }, base).pages.length, 7)
})

test('空白开局不伪造台词，分页加载不改变已有的回合和段落标识', () => {
  assert.deepEqual(replayPages({ opening: null, turns: [] }), [])
  const row = { turn: 17, input: '', body: '[一阵风吹过。]\r\n\r\n甲：*转过身*早。' }
  const latest = replayPages({ opening: null, turns: [row] })
  const expanded = replayPages({ opening: null, turns: [{ ...row, turn: 16 }, row] })
  assert.deepEqual(expanded.slice(-2), latest)
  assert.deepEqual(latest.map(p => p.id), ['17-0', '17-1'])
  assert.equal(latest[0].background, null)
})


test('历史台词缺少动作块时保留整行，正文与玩家输入互不混用', () => {
  const [input, speech, note] = replayPages({
    turns: [{turn: 1, input: '闻到了咖啡香。', body: '店员：欢迎光临。\n\n[窗外下起小雨。]'}]
  })
  assert.equal(speech.speaker, null)
  assert.equal(speech.text, '店员：欢迎光临。')
  assert.equal(input.text, '闻到了咖啡香。')
  assert.equal(input.speaker, null)
  assert.equal(note.text, '[窗外下起小雨。]')
})

test('逐轮按输入原文署名，切换角色不重标旧页，动作与未署名输入作旁白', () => {
  const turns = [
    {turn: 1, input: '嘉祥：早安。\n[抬头看钟，时间是 08:30。]', body: '[门铃响了。]'},
    {turn: 2, input: '香草 : *点头* 好。\n没有署名。', body: '[风吹过。]'},
    {turn: 3, input: '09:30\nhttps://example.org\n[时间：下午]\n嘉祥：', body: '下一页。'}
  ]
  const pages = replayPages({turns})
  assert.deepEqual(pages.slice(0,6).map(p => [p.id,p.speaker,p.text]), [
    ['1-input-0','嘉祥','早安。'], ['1-input-1',null,'[抬头看钟，时间是 08:30。]'],
    ['1-0',null,'[门铃响了。]'], ['2-input-0','香草','*点头* 好。'],
    ['2-input-1',null,'没有署名。'], ['2-0',null,'[风吹过。]']
  ])
  assert.ok(pages.slice(6).every(p => p.speaker === null))
  assert.deepEqual(pages.slice(3),replayPages({turns: turns.slice(1)}))
})

test('回看区分玩家输入与后续正文，格式化不更改原文和独立预览', () => {
  const rows = replayPages({turns:[{
    turn: 5, input: '[递出菜单]', body: '店员：*微笑*请坐。\n[烤箱响了一声。]'
  }]})
  const {pages} = readStory({title:'茶点', pages:rows}, base)
  assert.deepEqual(pages.map(p => p.origin), ['input', 'body', 'body'])
  assert.deepEqual(pages.map(pageText), ['递出菜单', '（微笑）请坐。', '烤箱响了一声。'])
  assert.equal(pages[0].text, '[递出菜单]')
  assert.equal(pageAction(pages[0]), '递出菜单')
  assert.equal(pages[1].text, '*微笑*请坐。')
  const preview = readStory({title:'预览', pages:[{...page('a', []), text:'[独立片段]'}]}, base)
  assert.equal(pageText(preview.pages[0]), '[独立片段]')
})

test('ADV 只排版整段玩家动作，台词、链接和多个方括号保持原文', () => {
  const turns = [{turn: 1, input: '嘉祥：[请稍候]\n[动作一][动作二]\n前缀[动作]\n[开门]\n[链接](目标)', body: '[门铃响了。]'}]
  const pages = replayPages({turns})
  assert.deepEqual(pages.map(pageAction), [null, null, null, '开门', null, null])
  assert.deepEqual(pages.map(pageText), ['[请稍候]', '[动作一][动作二]', '前缀[动作]', '开门', '[链接](目标)', '门铃响了。'])
})

test('生成中的回复只预览第一段，署名和动作与提交后相同，不生成历史页标识', () => {
  assert.equal(pendingLine(undefined),undefined)
  assert.equal(pendingLine('   '),undefined)
  for (const input of ['嘉祥：请坐。','\n[端起杯子，\n走到窗前。]\n请坐。',':help','未署名\n第二段']) {
    const line=pendingLine(input)
    assert(line)
    const [first]=replayPages({turns:[{turn:1,input,body:'正文'}]})
    assert.equal(pageText(line),pageText(first))
    assert.equal(pageAction(line),pageAction(first))
    assert.equal(line.speaker,first.speaker)
    assert.equal('id' in line || 'turn' in line,false)
  }
})

test('同镜两人按正文和发言进度换脸，补全、回退、重播、书签和溢出都只提交当前目标', t => {
  const {element} = fakeStage(t)
  const change = {initial:'neutral',initial_eye:null,after:[{phrase:'给香草的',target:'surprise',eye:'circle_eyes'}]}
  const rows = replayPages({turns:[{turn:6,input:'',body:'巧克力：*给香草的*👩‍🍳给香草的呀！\n[门响。]',
    direction:[
      {camera:'normal',cue:'hold', action:null,actors:[
        {id:'chocola',x:30,focus:true,expression:{initial:'smile',initial_eye:'star_eyes',after:[]}},
        {id:'vanilla',x:70,focus:true,expression:change}
      ]},
      {camera:'normal',cue:'hold', action:null,actors:[
        {id:'chocola',x:30,focus:true,expression:{initial:'neutral',initial_eye:null,after:[]}},
        {id:'vanilla',x:70,focus:true,expression:{initial:'surprise',initial_eye:'circle_eyes',after:[]}}
      ]}
    ]
  }]})
  const {pages} = readStory({title:'饼干',pages:rows},base)
  let tick!: FrameRequestCallback
  globalThis.requestAnimationFrame = callback => { tick = callback; return 1 }
  t.mock.method(performance,'now',()=>0)
  const sent: Parameters<IdleStage['expression']>[] = []
  const animation: IdleStage = {
    ...noLift,
    canPresent() {return true},
    actor(_id,img) {return img}, expression(...args) {sent.push(args)},
    mouth() {return true}, silence() {},
    prepare() {}, sync() {}, prune() {}, wake() {}, destroy() {}
  }
  const words = {clientHeight:80, scrollHeight:80, scrollTop:0, firstChild:{text:''},
    replaceChildren(child:{text:string}) { this.firstChild = child }}
  const surface: Parameters<typeof createPlayback>[2] = {
    words:words as unknown as HTMLElement, art:element,
    idleSession:{attach:()=>animation, destroy() {}, preload() {}},
    speed:()=> 'normal', reduced:()=> false, paused:()=> false, visible:()=> true,
    showText() {}, onPage() {}, onAuto() {}, onComplete() {}, onOverflow() {}
  }
  const reader = createPlayback('饼干', pages, surface)
  const initial = [['chocola','smile','star_eyes',true],['vanilla','neutral',null,true]]
  const settled = [['chocola','smile','star_eyes',true],['vanilla','surprise','circle_eyes',true]]
  reader.start(0)
  tick(10*47)
  assert.equal(words.firstChild.text,'（给香草的）👩‍🍳给香草')
  assert.deepEqual(sent.splice(0),initial)
  const before = reader.bookmark()
  tick(12*47)
  assert.equal(words.firstChild.text,'（给香草的）👩‍🍳给香草的呀')
  const after = reader.bookmark()
  reader.advance()
  assert.deepEqual(sent.splice(0),[])
  tick(3000)
  assert.deepEqual(sent.splice(0),[['vanilla','surprise','circle_eyes',false]])
  reader.advance()
  assert.deepEqual(sent.splice(0),[['vanilla','surprise','circle_eyes',true],['chocola','neutral',null,false],['vanilla','surprise','circle_eyes',false]])
  reader.back()
  assert.deepEqual(sent.splice(0),[['chocola','neutral',null,true],...settled])
  reader.replay()
  assert.deepEqual(sent.splice(0),initial)
  reader.advance()
  assert.deepEqual(sent.splice(0),[])
  surface.speed = ()=>'instant'
  reader.start(0,before)
  assert.equal(words.firstChild.text,'（给香草的）👩‍🍳给香草')
  assert.deepEqual(sent.splice(0),initial)
  tick(20)
  assert.deepEqual(sent.splice(0),[['vanilla','surprise','circle_eyes',false]])
  surface.speed = ()=>'normal'
  reader.start(0,after)
  assert.deepEqual(sent.splice(0),settled)
  reader.start(0,{...before,id:pages[1].id,furthest:pages[1].id},true)
  assert.equal(reader.bookmark().complete,true)
  assert.equal(reader.furthest(),1)
  assert.deepEqual(sent.splice(0),settled)
  reader.replay()
  words.scrollHeight = 120
  tick(47)
  assert.equal(words.firstChild.text,'（给香草的）👩‍🍳给香草的呀！')
  assert.deepEqual(sent.splice(0),initial)
  tick(3000)
  assert.deepEqual(sent.splice(0),[['vanilla','surprise','circle_eyes',false]])
  words.scrollHeight = 80
  surface.speed = ()=>'instant'
  reader.replay()
  assert.deepEqual(sent.splice(0),initial)
  tick(3000)
  assert.deepEqual(sent.splice(0),[['vanilla','surprise','circle_eyes',false]])
  reader.destroy()
})

const spokenLine = '这盘刚烤好的饼干是送给你的。'
function speechPages() {
  const shot: Direction = {camera:'normal', cue:'hold', action:null, actors:[
    {id:'chocola', x:30, focus:false, expression:null},
    {id:'vanilla', x:70, focus:true, expression:{initial:'neutral',initial_eye:null,after:[]}}
  ]}
  const first = '巧克力：*点头*' + spokenLine
  const other = '香草：*笑*嗯。'
  const rows = replayPages({turns:[
    {turn:1, input:'', body:[first,first,other].join('\n'), direction:[shot,{...shot,action:'lift'},shot]},
    {turn:2, input:'', body:first, direction:[shot]}
  ]})
  return readStory({title:'口型',pages:rows},base).pages
}
function speechReader(t: TestContext, pages = speechPages()) {
  const {element} = fakeStage(t)
  let now = 0, frame: FrameRequestCallback | undefined
  t.mock.method(performance,'now',()=>now)
  globalThis.requestAnimationFrame = callback => {
    assert.equal(frame, undefined)
    frame = callback
    return 1
  }
  globalThis.cancelAnimationFrame = () => { frame = undefined }
  const state = {ready:true, paused:false, idlePaused:false, canEnd:true, reduced:false, ended:false, auto:false}
  const samples: [string, number][] = []
  const faces: Parameters<IdleStage['expression']>[] = []
  let syncs = 0
  const animation: IdleStage = {
    ...noLift,
    canPresent() {return state.ready && !state.reduced},
    actor(_id,img) {return img}, expression(...args) {faces.push(args)}, prepare() {}, sync() {syncs++}, prune() {}, wake() {}, destroy() {},
    mouth(id,value) {samples.push([id,value]); return state.ready},
    silence() {samples.push(['closed',0])}
  }
  const words = {clientHeight:80, scrollHeight:80, scrollTop:0, firstChild:{text:''},
    replaceChildren(child:{text:string}) { this.firstChild = child }}
  const surface: Parameters<typeof createPlayback>[2] = {
    words:words as unknown as HTMLElement, art:element,
    idleSession:{attach:()=>animation, destroy() {}, preload() {}},
    speed:()=> 'instant', reduced:()=>state.reduced, paused:()=>state.paused,
    idlePaused:()=>state.idlePaused, canEnd:()=>state.canEnd, visible:()=> true,
    showText() {}, onPage() {}, onAuto(value) {state.auto = value}, onComplete() {}, onOverflow() {},
    onEnd() {state.ended = true}
  }
  const reader = createPlayback('口型', pages, surface)
  function step(ms: number) {
    const callback = frame
    frame = undefined
    now += ms
    callback?.(now)
  }
  return {reader, surface, animation, element, state, words, samples, faces, step, elapse(ms: number) {now += ms}, pending:()=>frame, syncs:()=>syncs}
}

test('模型微跳独立于转场时长，点按归位，重播只启动一次，回看与书签不补跳', t => {
  const {reader, animation, element, step, state, syncs} = speechReader(t)
  const starts: string[] = []
  let playing = false
  animation.startLift = id => {
    assert(syncs() > 0 && !playing)
    starts.push(id)
    playing = true
    return true
  }
  animation.stopLift = () => { playing = false }
  animation.lifting = () => playing
  reader.start(1)
  step(200)
  assert.equal((element.children[1] as HTMLElement).style.translate, '')
  const mark = reader.bookmark()
  step(300)
  assert(!reader.bookmark().complete)
  assert.deepEqual(starts,['vanilla'])
  reader.advance()
  assert(!playing && reader.bookmark().complete)
  reader.replay()
  assert(playing)
  reader.replay()
  assert(playing)
  playing = false
  step(950)
  assert(reader.bookmark().complete)
  reader.goTo(1)
  reader.start(1, mark)
  step(300)
  state.reduced = true
  reader.replay()
  assert.deepEqual(starts,['vanilla','vanilla','vanilla'])
  assert(!playing)
  reader.destroy()
})

test('暂停或隐藏舞台下延迟选择微跳，恢复后走原生微跳，书签与跳过不补跳', t => {
  const {reader, animation, element, step, state, syncs} = speechReader(t)
  const starts: string[] = []
  let playing = false
  animation.startLift = id => {
    if (state.paused) return false
    starts.push(id)
    playing = true
    return true
  }
  animation.stopLift = () => { playing = false }
  animation.lifting = () => playing

  state.paused = true
  reader.start(1)
  assert.deepEqual(starts, [])
  assert.equal((element.children[1] as HTMLElement).style.translate, '')
  const beforeSync = syncs()

  state.paused = false
  reader.wake()
  step(16)
  assert(syncs() > beforeSync)
  assert.deepEqual(starts, ['vanilla'])
  assert(playing)
  assert.equal((element.children[1] as HTMLElement).style.translate, '')

  // A bookmark restored while paused must still suppress native and CSS lift once resumed.
  step(184)
  const mark = reader.bookmark()
  state.paused = true
  reader.start(1, mark)
  state.paused = false
  reader.wake()
  step(16)
  assert.deepEqual(starts, ['vanilla'])
  assert(!playing)
  assert.equal((element.children[1] as HTMLElement).style.translate, '')

  // Finishing while paused must clear any deferred lift so resuming never triggers it.
  state.paused = true
  reader.replay()
  reader.advance()
  state.paused = false
  reader.wake()
  step(16)
  assert.deepEqual(starts, ['vanilla'])
  assert(!playing)
  reader.destroy()
})

test('动态模型拒绝微跳或晚到时回退静态舞台位移，本页不补播', t => {
  const {reader, animation, element, step, state} = speechReader(t)
  let attempts = 0
  let allow = false
  animation.startLift = () => { attempts++; return allow }

  // Ready model rejects lift (e.g. missing vertical channel or looping track): fall back to CSS hop once.
  reader.start(1)
  step(200)
  assert.equal(attempts, 1)
  assert.equal((element.children[1] as HTMLElement).style.translate, '0cqw -0.82cqh')
  step(200)
  assert.equal((element.children[1] as HTMLElement).style.translate, '')
  assert.equal(attempts, 1)
  assert(reader.bookmark().complete)

  // Model arrives mid-jump: stay on the committed CSS hop without retrying native lift.
  state.ready = false
  allow = false
  reader.replay()
  step(100)
  assert.equal(attempts, 2)
  assert.notEqual((element.children[1] as HTMLElement).style.translate, '')
  state.ready = true
  allow = true
  step(100)
  assert.equal(attempts, 2)
  assert.equal((element.children[1] as HTMLElement).style.translate, '0cqw -0.82cqh')
  step(200)
  assert.equal((element.children[1] as HTMLElement).style.translate, '')
  reader.destroy()
})

function reactionPage(text: string, first: string, last: string, final = 'smile'): Page {
  const actors = [
    {...actor('chocola',30), expression:{initial:'surprise', initial_eye:null, after:[
      {phrase:first, target:'sad', eye:null}, {phrase:last, target:final, eye:null}
    ]}},
    {...actor('vanilla',70), expression:{initial:'neutral',initial_eye:null,after:[{phrase:first,target:'surprise',eye:null}]}}
  ]
  const row = {...page('react',actors), origin:'body', text, speaker:'巧克力'}
  return readStory({title:'演出',pages:[row]},base).pages[0]
}

test('瞬显保留页首和两次变化，组合字素同词独立计时，暂停冻结，末字与收口同帧', t => {
  const row = reactionPage('e\u0301甲乙丙丁，嗯','e','嗯')
  const {reader, faces, samples, step, state, pending} = speechReader(t,[row])
  const {spans:[first], speech} = plan(row.text)
  const deadline = Math.ceil(first.start + (first.end - first.start) / first.count)
  reader.start(0)
  const initial = [['chocola','surprise',null,true],['vanilla','neutral',null,true]]
  assert.deepEqual(faces.splice(0),initial)
  step(deadline - 1)
  assert.deepEqual(faces,[])
  step(1)
  assert.deepEqual(faces.splice(0),[['vanilla','surprise',null,false]])
  state.paused = true
  reader.wake()
  step(15000)
  state.paused = false
  reader.wake()
  step(599 - deadline)
  assert.deepEqual(faces,[])
  step(1)
  assert.deepEqual(faces.splice(0),[['chocola','sad',null,false]])
  step(speech - 601)
  assert.deepEqual(faces,[])
  step(1)
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,false]])
  assert.deepEqual(samples.at(-1),['closed',0])
  assert(!pending())
  reader.replay()
  assert.deepEqual(faces.splice(0),initial)
  const oldFrame = pending()!
  reader.replay()
  assert.deepEqual(faces.splice(0),initial)
  oldFrame(150000)
  assert.deepEqual(faces,[])
  step(speech)
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,false],['vanilla','surprise',null,false]])
  reader.destroy()
})

test('过密目标只留已到期的最后一项，合并后回到原表情时不重播', t => {
  const text = '甲乙丙丁戊己庚辛'
  const rows = [reactionPage(text,'甲','乙'), {...reactionPage(text,'甲','乙','surprise'),id:'same'}]
  const {reader, faces, step} = speechReader(t,rows)
  reader.start(0)
  faces.length = 0
  step(350)
  assert.deepEqual(faces.splice(0),[['vanilla','surprise',null,false]])
  step(249)
  assert.deepEqual(faces,[])
  step(1)
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,false]])
  reader.start(1)
  faces.length = 0
  step(600)
  assert.deepEqual(faces,[['vanilla','surprise',null,false]])
  reader.destroy()
})

test('末字收口后仍等待短语完整显示，下一页继承相同目标不占间隔', t => {
  const text = '啊' + ' '.repeat(20) + '！'
  const first = {...actor('chocola',50),expression:{initial:'neutral',initial_eye:null,after:[{phrase:text,target:'surprise',eye:null}]}}
  const rows:Page[] = [{...page('slow',[first]),origin:'body',speaker:'巧克力',text},
    reactionPage('甲乙丙丁戊己庚辛','甲','辛')]
  const {reader, surface, faces, samples, step, words} = speechReader(t,rows)
  surface.speed = ()=>'slow'
  reader.start(0)
  step(82)
  step(plan(text).speech)
  assert.deepEqual(samples.at(-1),['closed',0])
  assert.deepEqual(faces.splice(0),[['chocola','neutral',null,true]])
  assert(!words.firstChild.text.endsWith('！'))
  step(2000)
  assert.deepEqual(faces.splice(0),[['chocola','surprise',null,false]])
  surface.speed = ()=>'instant'
  reader.advance()
  faces.length = 0
  step(350)
  assert.deepEqual(faces,[['chocola','sad',null,false],['vanilla','surprise',null,false]])
  reader.destroy()
})

test('仅切换或撤回漫画眼时同样参与间隔、离页结算与跨页 null 继承', t => {
  const first = {...actor('chocola',50), expression:{
    initial:'neutral', initial_eye:'circle_eyes',
    after:[{phrase:'甲',target:'neutral',eye:null}]
  }}
  const second = {...actor('chocola',50), expression:{
    initial:'neutral', initial_eye:null,
    after:[{phrase:'甲',target:'neutral',eye:'star_eyes'}, {phrase:'辛',target:'neutral',eye:null}]
  }}
  const rows: Page[] = [
    {...page('p1',[first]), origin:'body', speaker:'巧克力', text:'甲乙丙丁戊己庚辛'},
    {...page('p2',[second]), origin:'body', speaker:'巧克力', text:'甲乙丙丁戊己庚辛'},
    {...page('p3',[]), origin:'body', speaker:null, text:'结束。'}
  ]
  const {reader, faces, step} = speechReader(t, rows)
  // Page 1: eye-only page-start change (neutral/null -> neutral/circle_eyes) enforces 600ms spacing.
  reader.start(0)
  assert.deepEqual(faces.splice(0), [['chocola','neutral','circle_eyes',true]])
  step(599)
  assert.deepEqual(faces, [])
  step(1)
  assert.deepEqual(faces.splice(0), [['chocola','neutral',null,false]])
  // Page 2: inherits the null eye cleared by page 1's last reaction, so no page-start spacing delay.
  reader.advance()
  assert.deepEqual(faces.splice(0), [['chocola','neutral',null,true], ['chocola','neutral',null,false]])
  step(350)
  assert.deepEqual(faces.splice(0), [['chocola','neutral','star_eyes',false]])
  // Leaving mid-page settles the pending eye-only clear back to null.
  reader.advance()
  assert.deepEqual(faces.splice(0), [['chocola','neutral',null,true]])
  reader.destroy()
})

test('玩家回复即时展示并只驱动听者，手动跨页、回看、结束和销毁不留下排队目标', t => {
  const {reader, surface, faces, samples, step, state, pending} = speechReader(t,[page('start',[])])
  reader.start(0)
  surface.speed = ()=>'slow'
  const reply = {...reactionPage('甲乙丙丁戊己庚辛','甲','辛'),origin:'input',turn:2}
  reader.append([reply,{...page('next',[]),turn:2}],'reply')
  assert(reader.bookmark().complete)
  faces.length = 0
  step(600)
  assert.deepEqual(faces.splice(0),[['chocola','sad',null,false],['vanilla','surprise',null,false]])
  reader.advance()
  assert.equal(reader.current(),'next')
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,true],['vanilla','surprise',null,true]])
  step(8000)
  assert.deepEqual(faces,[])
  reader.back()
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,true],['vanilla','surprise',null,true]])
  reader.append([{...reply,id:'end',turn:3}],'reply')
  faces.length = 0
  state.canEnd = false
  reader.advance()
  assert(!state.ended)
  assert.deepEqual(faces,[])
  state.canEnd = true
  reader.advance()
  assert(state.ended)
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,true],['vanilla','surprise',null,true]])
  step(9000)
  assert.deepEqual(faces,[])
  reader.replay()
  reader.advance()
  reader.destroy()
  assert(!pending())
  assert.deepEqual(samples,[])
})

test('镜外发言只等可见听者最后一次过渡，静态降级与减少动态不延长阅读', t => {
  const line = {...reactionPage('今天来帮忙的是谁呢','今天','谁呢'),speaker:'店员'}
  const {reader, state, faces, samples, step} = speechReader(t,[line,page('next',[])])
  const {speech} = plan(line.text)
  const wait = 1400 + 72 * line.text.length
  assert(wait < speech)
  reader.start(0)
  reader.setAuto(true)
  step(800)
  step(wait - 800)
  assert.equal(reader.current(),'react')
  step(speech - wait)
  assert.deepEqual(faces.at(-1),['chocola','smile',null,false])
  step(599)
  assert.equal(reader.current(),'react')
  step(1)
  assert.equal(reader.current(),'next')
  assert.deepEqual(samples,[])
  for (const reduced of [false,true]) {
    state.ready = reduced
    state.reduced = reduced
    reader.start(0)
    reader.setAuto(true)
    step(wait)
    assert.equal(reader.current(),'next')
  }
  reader.destroy()
})

test('旁白只等文字，标点可立即触发，读完后继续处理间隔内的反应', t => {
  const line = {...reactionPage('……雨停了','……','停了'),speaker:null}
  const {reader, surface, faces, step, samples, pending} = speechReader(t,[line])
  surface.speed = ()=>'slow'
  reader.start(0)
  faces.length = 0
  step(82)
  assert.deepEqual(faces,[])
  step(82)
  assert.deepEqual(faces.splice(0),[['vanilla','surprise',null,false]])
  reader.advance()
  assert(reader.bookmark().complete)
  step(600 - 164)
  assert.deepEqual(faces,[['chocola','smile',null,false]])
  assert.deepEqual(samples,[])
  assert(!pending())
  reader.destroy()
})

test('手动停留在已完成页满间隔后翻页或结束不再重复定格，暂停期间不计入过渡时钟', t => {
  const line = {...reactionPage('……雨停了','……','停了'),speaker:null}
  const {reader, state, faces, step, elapse, pending, syncs} = speechReader(t,[line,page('next',[])])

  // Elapsing >= 600ms unpaused after rAF stops settles the actor without redundant restore=true.
  reader.start(0)
  faces.length = 0
  step(600)
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,false]])
  assert(!pending())
  const syncsBefore = syncs()
  elapse(600)
  reader.advance()
  assert.equal(reader.current(),'next')
  assert.deepEqual(faces,[])
  assert.equal(syncs(), syncsBefore + 1)

  // Leaving immediately (< 600ms unpaused) still settles with restore=true.
  reader.start(0)
  faces.length = 0
  step(600)
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,false]])
  assert(!pending())
  elapse(599)
  reader.advance()
  assert.equal(reader.current(),'next')
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,true]])

  // Pausing while < 600ms, waiting 5000ms while paused, unpausing and immediately advancing still settles.
  reader.start(0)
  faces.length = 0
  step(600)
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,false]])
  assert(!pending())
  elapse(200)
  state.paused = true
  reader.wake()
  elapse(5000)
  state.paused = false
  reader.wake()
  reader.advance()
  assert.equal(reader.current(),'next')
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,true]])

  // Unpaused time before pause plus unpaused time after resume accumulates accurately without leaking pause time.
  reader.start(0)
  faces.length = 0
  step(600)
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,false]])
  assert(!pending())
  elapse(200)
  state.paused = true
  reader.wake()
  elapse(5000)
  state.paused = false
  reader.wake()
  step(16)
  assert(!pending())
  elapse(384)
  reader.advance()
  assert.equal(reader.current(),'next')
  assert.deepEqual(faces,[])

  // Waking after idle >= 600ms (e.g. toggling auto) flushes the idle expression clock before scheduling.
  reader.start(0)
  faces.length = 0
  step(600)
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,false]])
  assert(!pending())
  elapse(600)
  reader.setAuto(true)
  reader.wake()
  step(16)
  reader.advance()
  assert.equal(reader.current(),'next')
  assert.deepEqual(faces,[])

  // Deferred reply landing after a long pause does not flush paused time before leaving the old page.
  reader.start(0)
  faces.length = 0
  step(600)
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,false]])
  assert(!pending())
  elapse(200)
  state.paused = true
  reader.wake()
  reader.append([{...page('reply-end',[]),origin:'input',turn:2}],'reply')
  elapse(5000)
  state.paused = false
  reader.wake()
  assert.equal(reader.current(),'reply-end')
  assert.deepEqual(faces.splice(0),[['chocola','smile',null,true]])
  reader.destroy()

  // Final page onEnd() also flushes unpaused idle time before leave().
  const ending = speechReader(t,[line])
  ending.reader.start(0)
  ending.faces.length = 0
  ending.step(600)
  assert.deepEqual(ending.faces.splice(0),[['chocola','smile',null,false]])
  assert(!ending.pending())
  const endSyncs = ending.syncs()
  ending.elapse(600)
  ending.reader.advance()
  assert.equal(ending.state.ended, true)
  assert.deepEqual(ending.faces,[])
  assert.equal(ending.syncs(), endSyncs)
  ending.reader.destroy()
})

test('瞬显后继续开合，同人连页从零起算，抢话、结束和销毁立即收口', t => {
  const {reader, samples, step, state, pending} = speechReader(t)
  const {spans,speech} = plan(spokenLine)
  const open = ['chocola',mouthAt(spans,180)]
  const closed = ['closed',0]
  reader.start(0)
  assert(reader.bookmark().complete)
  step(180)
  reader.advance()
  step(180)
  assert.deepEqual(samples.splice(0), [open,closed,open])
  reader.advance() // Finish camera motion without affecting speech.
  step(60)
  reader.advance()
  step(180)
  assert.deepEqual(samples.splice(0), [
    ['chocola',mouthAt(spans,240)],closed,['vanilla',mouthAt(plan('嗯。').spans,180)]
  ])
  reader.advance()
  step(180)
  reader.advance()
  assert(state.ended)
  assert.deepEqual(samples.splice(0), [closed,open,closed])
  step(500)
  reader.replay()
  step(180)
  step(speech - 180)
  assert(!pending())
  reader.wake()
  step(180)
  assert.deepEqual(samples.splice(0), [open,closed])
  reader.replay()
  step(180)
  reader.destroy()
  assert.deepEqual(samples, [open,closed])
  assert(!pending())
})

test('出字越过前置动作才起算，补全、变速和暂停不改口型进度，书签和回看不补播', t => {
  const {reader, surface, samples, step, state, words, elapse} = speechReader(t)
  const {spans} = plan(spokenLine)
  surface.speed = ()=>'slow'
  reader.start(1)
  step(220 + 4 * 82)
  assert.equal(words.firstChild.text,'（点头）')
  step(82 * 3)
  assert.equal(words.firstChild.text,'（点头）这盘刚')
  assert.deepEqual(samples,[])
  step(160)
  const mark = reader.bookmark()
  elapse(20)
  surface.speed = ()=>'fast'
  reader.wake()
  step(20)
  reader.advance()
  state.paused = true
  state.idlePaused = true
  reader.wake()
  step(60000)
  state.paused = false
  state.idlePaused = false
  reader.wake()
  step(60)
  assert.deepEqual(samples.splice(0), [160,200,260].map(ms=>['chocola',mouthAt(spans,ms)]))
  state.paused = true
  reader.wake()
  step(60000)
  state.paused = false
  reader.wake()
  step(60)
  assert.deepEqual(samples.splice(0), [['closed',0],['chocola',mouthAt(spans,320)]])
  reader.start(1,mark)
  step(4000)
  reader.back()
  step(180)
  assert.deepEqual(samples.splice(0), [['closed',0]])
  reader.replay()
  words.scrollHeight = 120
  step(22)
  assert(reader.bookmark().complete)
  reader.setAuto(true)
  step(180)
  assert(!state.auto)
  step(70)
  assert.deepEqual(samples,[180,250].map(ms=>['chocola',mouthAt(spans,ms)]))
  reader.destroy()
})

test('首次进入未读回合时播放，回看定位至已读回合不重复开口', t => {
  const {reader, step, samples} = speechReader(t)
  reader.start(0)
  reader.latest()
  step(180)
  assert.deepEqual(samples.at(-1), ['chocola',mouthAt(plan(spokenLine).spans,180)])
  reader.back()
  samples.length = 0
  reader.latest()
  step(180)
  assert.deepEqual(samples,[])
  reader.destroy()
})

test('自动阅读与口型并行，仅等可见发言者收口，在回合末停下', t => {
  const {reader, state, step, samples} = speechReader(t)
  const {speech,spans} = plan(spokenLine)
  const wait = 1400 + 72 * (4 + spokenLine.length)
  assert(speech > wait)
  state.ready = false
  reader.start(0)
  reader.setAuto(true)
  step(400)
  state.ready = true
  step(120)
  assert.deepEqual(samples.at(-1), ['chocola',mouthAt(spans,520)])
  step(speech - 521)
  assert.equal(reader.current(),'1-0')
  step(1)
  assert.equal(reader.current(),'1-1')
  state.ready = false
  step(400)
  step(wait)
  assert.equal(reader.current(),'1-2')
  assert(!state.auto)
  state.ready = true
  step(10000)
  assert.equal(reader.current(),'1-2')
  reader.start(0)
  state.reduced = true
  reader.wake()
  reader.setAuto(true)
  step(wait)
  assert.equal(reader.current(),'1-1')
  reader.destroy()
})

test('末页忙碌时不误断口型，主动收口后暂停恢复不再续演', t => {
  const {reader, surface, state, samples, step, pending} = speechReader(t)
  const {spans} = plan(spokenLine)
  state.canEnd = false
  reader.start(3)
  step(180)
  reader.advance()
  assert.equal(state.ended, false)
  step(60)
  assert.deepEqual(samples.splice(0), [180,240].map(ms=>['chocola',mouthAt(spans,ms)]))
  state.canEnd = true
  reader.advance()
  assert.equal(state.ended, true)
  assert.deepEqual(samples.splice(0), [['closed',0]])
  state.paused = true
  reader.wake()
  state.paused = false
  reader.wake()
  step(180)
  assert.deepEqual(samples, [])
  assert(!pending())

  // Mirror opening reply before or during speech: permanently end this page's mouth.
  reader.replay()
  step(180)
  reader.silence()
  state.paused = true
  reader.wake()
  state.paused = false
  reader.wake()
  step(180)
  assert.deepEqual(samples.splice(0), [['chocola',mouthAt(spans,180)],['closed',0]])
  assert(!pending())

  surface.speed = ()=>'slow'
  reader.replay()
  step(82)
  reader.silence()
  state.paused = true
  reader.wake()
  state.paused = false
  reader.wake()
  step(2000)
  assert.deepEqual(samples, [])
  reader.destroy()
})

test('短句收口后仍等待原有阅读时间', t => {
  const {reader, step} = speechReader(t)
  reader.start(3)
  reader.append([{...page('short', [actor('chocola',50)]),turn:3,origin:'body',speaker:'巧克力',text:'嗯'},
    {...page('next',[]),turn:3}])
  reader.setAuto(true)
  step(plan('嗯').speech)
  assert.equal(reader.current(),'short')
  step(1400 + 72 - plan('嗯').speech)
  assert.equal(reader.current(),'next')
  reader.destroy()
})

test('回看保留已读范围，载入更早历史恢复位置，收到新回合不打断旧页或暂停', t => {
  const { element } = fakeStage(t)
  let paused = false, current: Position | undefined, more: boolean | undefined
  const words = {clientHeight:80, scrollHeight:160, scrollTop:0, firstChild:{text:''},
    replaceChildren(child:{text:string}) { this.firstChild = child }}
  const surface: Parameters<typeof createPlayback>[2] = {
    words: words as unknown as HTMLElement, art: element,
    speed: () => 'instant', reduced: () => false, paused: () => paused, visible: () => true,
    showText() {}, onPage(p) {current = p}, onAuto() {}, onComplete() {}, onOverflow(value) {more = value}
  }
  const turn = (n:number) => replayPages({turns:[{turn:n, input:'问候。', body:'[窗外下雨了。]'}]})
  const originalPages = [...turn(2), ...turn(3)]
  const first = createPlayback('记录', originalPages, surface)
  first.start(3)
  first.goTo(1)
  assert.equal(first.furthest(), 3)
  assert.equal(more, true)
  words.scrollTop = 80
  first.measure()
  assert.equal(more, false)
  const bookmark = first.bookmark()
  first.destroy()
  const next = createPlayback('记录', [...turn(1), ...originalPages], surface)
  next.start(3, bookmark)
  assert.equal(next.furthest(), 5)
  assert.equal(next.current(), '2-0')
  assert.equal(words.scrollTop, 80)
  assert.equal(next.bookmark().complete, true)
  next.append(turn(4))
  assert.equal(current?.total, 8)
  assert.equal(next.current(), '2-0')
  assert.equal(next.furthest(), 5)
  next.latest()
  assert.equal(next.current(), '4-input-0')
  paused = true
  next.append(turn(5))
  assert.equal(next.current(), '4-input-0')
  paused = false
  next.latest()
  next.append(turn(6))
  assert.equal(next.current(), '6-input-0')
  next.goTo(1)
  surface.speed = () => 'slow'
  words.scrollHeight = words.clientHeight
  next.append(turn(7),'reply')
  assert.equal(next.current(),'7-input-0')
  assert.equal(next.bookmark().complete,true)
  assert.equal(words.firstChild.text,'问候。')
  next.advance()
  assert.equal(next.current(),'7-0')
  paused = true
  next.append(turn(8),'reply')
  assert.equal(next.current(),'7-0')
  paused = false
  next.wake()
  assert.equal(next.current(),'8-input-0')
  assert.equal(next.bookmark().complete,true)
  paused = true
  next.append(turn(9),'reply')
  next.goTo(1)
  paused = false
  next.wake()
  assert.equal(next.current(),'1-0')
  next.latest()
  next.append(turn(10),'retain')
  assert.equal(next.current(),'9-input-0')
  next.destroy()
})

test('阅读暂停与待机暂停相互独立，未传入 idlePaused 时回退到 paused', t => {
  const { element } = fakeStage(t)
  const frames = new Map<number, FrameRequestCallback>()
  let nextFrame = 1
  globalThis.requestAnimationFrame = callback => {
    const id = nextFrame++
    frames.set(id, callback)
    return id
  }
  globalThis.cancelAnimationFrame = id => { frames.delete(id) }
  let now = 0
  t.mock.method(performance, 'now', () => now)

  let paused = false, idlePaused = false
  const attached: ((() => boolean) | undefined)[] = []
  let idleWakes = 0
  const animation: IdleStage = {
    ...noLift,
    canPresent() {return true},
    actor(_id, img) { return img },
    mouth() {return false}, silence() {},
    expression() {}, prepare() {}, sync() {}, prune() {},
    wake() { idleWakes++ }, destroy() {}
  }
  const words = {
    clientHeight: 80, scrollHeight: 80, scrollTop: 0, firstChild: { text: '' },
    replaceChildren(child: { text: string }) { this.firstChild = child }
  }
  const turn = (n: number) => replayPages({ turns: [{ turn: n, input: '早安。', body: '欢迎回来，今天天气真好。' }] })
  const surface: Parameters<typeof createPlayback>[2] = {
    words: words as unknown as HTMLElement, art: element,
    idleSession: { attach(_art, check) { attached.push(check); return animation }, destroy() {}, preload() {} },
    speed: () => 'slow', reduced: () => false, paused: () => paused, idlePaused: () => idlePaused,
    visible: () => true, showText() {}, onPage() {}, onAuto() {}, onComplete() {}, onOverflow() {}
  }
  const step = (delta: number) => {
    now += delta
    const pending = [...frames.values()]
    frames.clear()
    for (const cb of pending) cb(now)
  }

  const reader = createPlayback('待机暂停', turn(1), surface)
  const checkIdle = attached[0]
  assert(checkIdle)
  reader.start(1)
  assert.equal(frames.size, 1)
  assert.equal(checkIdle(), false)

  // Advance two slow glyphs, then pause reading only (composer / ideas).
  step(82 * 2)
  assert.equal(words.firstChild.text, '欢迎')
  assert.equal(reader.bookmark().complete, false)

  const wakesBefore = idleWakes
  paused = true
  reader.wake()
  assert.equal(idleWakes, wakesBefore + 1)
  assert.equal(checkIdle(), false)
  assert.equal(frames.size, 0)

  // Pausing idle too (other menu / confirm / log / guide) wakes idle to pause it.
  idlePaused = true
  reader.wake()
  assert.equal(idleWakes, wakesBefore + 2)
  assert.equal(checkIdle(), true)
  assert.equal(frames.size, 0)

  // Returning to reading-only pause wakes idle while keeping typewriter paused.
  idlePaused = false
  reader.wake()
  assert.equal(idleWakes, wakesBefore + 3)
  assert.equal(checkIdle(), false)
  assert.equal(frames.size, 0)
  assert.equal(words.firstChild.text, '欢迎')

  // Resuming reading continues the typewriter from the paused cursor.
  paused = false
  reader.wake()
  assert.equal(frames.size, 1)
  step(82)
  assert.equal(words.firstChild.text, '欢迎回')

  // A committed reply arriving while reading-only paused stays deferred across idle pauses.
  paused = true
  reader.wake()
  reader.append(turn(2), 'reply')
  assert.equal(reader.current(), '1-0')
  idlePaused = true
  reader.wake()
  assert.equal(checkIdle(), true)
  idlePaused = false
  reader.wake()
  assert.equal(checkIdle(), false)
  assert.equal(reader.current(), '1-0')
  assert.equal(frames.size, 0)
  paused = false
  reader.wake()
  assert.equal(reader.current(), '2-input-0')
  assert.equal(reader.bookmark().complete, true)
  reader.destroy()

  // Omitting idlePaused falls back to paused.
  const fallback = createPlayback('回退', turn(1), { ...surface, idlePaused: undefined })
  const checkFallback = attached[1]
  assert(checkFallback)
  paused = false
  assert.equal(checkFallback(), false)
  paused = true
  assert.equal(checkFallback(), true)
  fallback.destroy()
})

test('installPortraits 严格校验待机下界，拒绝非整数、越界或过浅下界并暴露 maxAnchorY', t => {
  t.after(() => installPortraits(layoutFixture))
  assert.equal(maxAnchorY(layoutFixture), 100)

  installPortraits(layoutFixture, undefined)
  assert.equal(idleBottom, undefined)
  installPortraits(layoutFixture, null)
  assert.equal(idleBottom, undefined)
  installPortraits(layoutFixture, 1600)
  assert.equal(idleBottom, 1600)
  installPortraits(layoutFixture, 1800)
  assert.equal(idleBottom, 1800)
  installPortraits(layoutFixture, 127)
  assert.equal(idleBottom, 127)

  // 1800 * 7% = 126, so bottom <= 126 fails the 7% gradient bound even when > anchorY (100)
  for (const invalid of [0, -1, 99, 100, 126, 1801, 1.5, NaN, Infinity, '1600', true, {}]) {
    assert.throws(() => installPortraits(layoutFixture, invalid), TypeError, String(invalid))
  }
  assert.equal(idleBottom, 127)

  const custom = structuredClone(layoutFixture)
  custom.actors[0].pairFrame = { anchorY: 260, crop: 800 }
  custom.actors[1].nearFrame = { anchorY: 320, crop: 550 }
  assert.equal(maxAnchorY(custom), 320)
  assert.throws(() => installPortraits(custom, 320), TypeError)
  installPortraits(custom, 321)
  assert.equal(idleBottom, 321)
})

test('只预热四页内第一组新角色，跳页后更新，不给已在场的人重复预热', () => {
  const seen:string[][]=[]
  const animation: IdleStage = {
    ...noLift,
    canPresent() {return true},
    prepare(ids) { seen.push([...ids]) }, actor(_id,img) {return img},
    mouth() {return false}, silence() {},
    sync() {}, prune() {}, wake() {}, destroy() {}, expression() {}
  }
  const pages = [['a'],['a'],['a'],['a'],['a'],['a','b','c'],['d']].map((ids,i) =>
    page(String(i),ids.map((id,k)=>actor(id,20+k*20))))
  for (const i of [0,1,5,6,2]) prepareIdle(animation,pages,i)
  assert.deepEqual(seen,[[],['b','c'],['d'],[],['b','c']])
})

test('renderStage 与 prepareStage 兼容待机图层包装，复用内层图片节点并在退场结束时触发 prune', t => {
  const { art, element, preload } = fakeStage(t)
  const wrappers = new Map<string, {
    firstElementChild: unknown
    dataset: Record<string, string>
    style: Record<string, string> & { setProperty(name: string, value: string): void }
    remove(): void
  }>()
  const actorCalls: [string, unknown, boolean][] = []
  let syncCalls = 0
  let pruneCalls = 0

  const mockIdle: IdleStage = {
    ...noLift,
    canPresent() {return true},
    mouth() {return false}, silence() {},
    actor(id, img, exiting) {
      actorCalls.push([id, img, exiting])
      const existing = wrappers.get(id)
      if (existing && existing.firstElementChild === img) return existing as unknown as HTMLElement
      const wrapper = {
        firstElementChild: img,
        dataset: {} as Record<string, string>,
        style: Object.assign({ translate: '', opacity: '', left: '', zIndex: '' } as Record<string, string>, {
          setProperty(name: string, value: string) { Reflect.set(this, name, value) }
        }),
        remove() {
          art.children = art.children.filter(el => el !== (wrapper as unknown))
        }
      }
      wrappers.set(id, wrapper)
      return wrapper as unknown as HTMLElement
    },
    prepare() {},
    expression() {},
    sync() { syncCalls++ },
    prune() { pruneCalls++ },
    wake() {},
    destroy() {}
  }

  const p1: Page = { ...page('p1', [{ ...actor('vanilla', 50), src: '/api/adv/actors/v1/vanilla.png' }]), camera: 'normal', cue:'cut', action:null }
  const p2: Page = { ...page('p2', [{ ...p1.actors[0], x: 31, focus: false }]), camera: 'normal', cue:'hold', action:null }
  const p3: Page = { ...page('p3', []), camera: 'empty', cue:'exit', action:null }

  // p1 with future p2: vanilla is wrapped and NOT redundantly preloaded for p2
  prepareStage(element, [p1, p2], 0, preload, mockIdle)(1)
  assert.equal(syncCalls, 1)
  assert.equal(pruneCalls, 0)
  assert.equal(actorCalls.length, 1)
  assert.equal(preload.upcoming.has(p2.actors[0].src), false)
  const firstImg = actorCalls[0][1]
  const firstWrapper = wrappers.get('vanilla')

  // p2 reuses the exact unwrapped <img> and wrapper node
  renderStage(element, p1, p2, preload, mockIdle)(1)
  assert.equal(syncCalls, 2)
  assert.equal(actorCalls.length, 2)
  assert.equal(actorCalls[1][1], firstImg)
  assert.equal(art.children.includes(firstWrapper as unknown as typeof art.children[number]), true)

  // p3 exits vanilla: prune fires only once progress reaches 1 and removes wrapper
  const exitPaint = renderStage(element, p2, p3, preload, mockIdle)
  assert.equal(actorCalls[2][2], true)
  exitPaint(0.5)
  assert.equal(syncCalls, 3)
  assert.equal(pruneCalls, 0)
  assert.equal(art.children.includes(firstWrapper as unknown as typeof art.children[number]), true)
  exitPaint(1)
  assert.equal(pruneCalls, 1)
  assert.equal(art.children.includes(firstWrapper as unknown as typeof art.children[number]), false)
})
