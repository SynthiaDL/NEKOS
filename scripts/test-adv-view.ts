import {choreography, pageTiming} from '../src/cli/repl/web/frontend/adv/motion.ts'
import type {Move, PoseState} from '../src/cli/repl/web/frontend/adv/staging.ts'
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
const noLift = {pose() {}, startLift: () => false, stopLift() {}, lifting: () => false}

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
    style = { left:'', zIndex:'', translate:'', transform:'', transformOrigin:'', opacity:'', setProperty(name:string, value:string) { Reflect.set(this,name,value) } }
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
    style: { setProperty(name: string, value: string) { Reflect.set(this, name, value) } },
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

test('入暮和开关灯只叠化背景，走近与转头中两层同取景，直切不拖慢微跳', async t => {
  const {art, element, preload} = fakeStage(t)
  const room = {...staged(undefined, {maple:50}, 'cut', []), background:'/room.png'}
  const light = {...staged(room, {maple:50}, 'hold', [move('toward','玩家','maple')], {playerNear:'maple'}),
    background:'/lamps-off.png', transition:'light' as const}
  const dusk = {...staged(light, {maple:50}, 'hold', [move('turn','玩家','maple','left')], {facing:'maple', pan:8}),
    background:'/rain.png', transition:'gradual' as const}
  const changes = (from:Page, to:Page) => renderStage(element,from,to,preload)
  changes(room,room)(1)
  const [morning, actor] = art.children
  await morning.load()
  const dim = changes(room,light)
  dim(0)
  const night = art.children[1]
  await night.load()
  dim(100/960)
  assert.equal(night.style.opacity,'0.5')
  assert.equal(morning.style.opacity,'1')
  assert.equal(morning.style.transform,night.style.transform)
  assert.equal(morning.style.transformOrigin,night.style.transformOrigin)
  assert.equal(actor.style.opacity,'1')
  dim(200/960)
  assert.deepEqual(art.children,[night,actor])
  dim(1)
  const rain = changes(light,dusk)
  rain(0)
  const exterior = art.children[1]
  await exterior.load()
  rain(.25)
  assert.equal(night.style.transform,exterior.style.transform)
  assert.equal(night.style.transformOrigin,exterior.style.transformOrigin)
  assert.equal(night.dataset.camera,exterior.dataset.camera)
  rain(.5)
  assert.equal(exterior.style.opacity,'0.5')
  assert.equal(night.style.opacity,'1')
  assert.equal(actor.style.opacity,'1')
  rain(1)
  assert.deepEqual(art.children,[exterior,actor])
  // A replay on the already visible destination uses the actual previous shot.
  const replay = changes(light,dusk)
  replay(.5)
  assert.deepEqual(art.children,[night,exterior,actor])
  replay(1)
  const cut = changes(dusk, {...dusk, staging:{...dusk.staging!,moves:[],start:dusk.staging!.state},
    background:light.background, transition:'cut', motion:'step', action:'lift'})
  cut(0)
  assert.deepEqual(art.children,[night,actor])
  assert.equal(night.style.opacity,'1')
  const y = () => Number.parseFloat(actor.style.translate.split(' ').at(-1)!)
  const before = y()
  cut(.5)
  assert.ok(Math.abs(before - y() - layoutFixture.motion.liftCqh) < 1e-6)
  cut(1)
  assert.equal(y(),before)
})

test('常规淡黑在黑点换掉背景和人物，旧分镜与同图跳时复用舞台，打断不残留遮罩', async t => {
  const {art, element, preload} = fakeStage(t)
  const black = () => Number(Reflect.get(art.style,'--adv-blackout'))
  const first: Page = {...page('first',[actor('vanilla',50)]),camera:'normal',cue:'cut'}
  const room: Page = {...page('room',[actor('maple',50)]),camera:'near',cue:'cut',
    background:'/room.png',transition:'travel'}
  renderStage(element,first,first,preload)(1)
  const [home, leaving] = art.children
  await home.load()
  const travel = renderStage(element,first,room,preload)
  travel(0)
  const [,bedroom,,arriving] = art.children
  await bedroom.load()
  travel(245/1200)
  assert.equal(black(),.5)
  assert.equal(home.style.opacity,'1')
  assert.equal(bedroom.style.opacity,'0')
  assert.equal(leaving.style.opacity,'1')
  assert.equal(arriving.style.opacity,'0')
  travel(490/1200)
  assert.equal(black(),1)
  assert.deepEqual(art.children,[bedroom,arriving])
  assert.equal(bedroom.style.opacity,'1')
  assert.equal(arriving.style.opacity,'1')
  travel(885/1200)
  assert.equal(black(),.5)
  travel(1)
  assert.equal(black(),0)
  const nextDay: Page = {...room,id:'next-day',transition:'skip'}
  renderStage(element,room,nextDay,preload)(.45)
  assert.deepEqual(art.children,[bedroom,arriving])
  assert.equal(bedroom.style.opacity,'1')
  assert.equal(black(),1)
  renderStage(element,nextDay,{...nextDay,transition:null},preload)(1)
  assert.equal(black(),0)
  assert.deepEqual(art.children,[bedroom,arriving])
})

test('同行过门保留人物与倾身，亮起后才启动一次待机模型微跳，补完直接归位', async t => {
  const {art, element, preload} = fakeStage(t)
  const poses: number[] = []
  const jumps: string[] = []
  const animation: IdleStage = {
    ...noLift,
    actor(_id,img){return img}, canPresent:()=>true,
    pose(_id,pose){poses.push(pose?.body_UD ?? 0)},
    startLift(id){jumps.push(id);return true},
    expression(){}, mouth:()=>false, silence(){}, prepare(){}, sync(){}, prune(){}, wake(){}, destroy(){}
  }
  const shop = staged(undefined,{maple:61},'cut',[move('lean_hold','maple','物件')],{leaning:[{id:'maple',dir:-1}]})
  const kitchen:Page = {...staged(shop,{maple:61},'hold',[]),background:'/kitchen.png',transition:'door',
    action:'lift',motion:'step'}
  renderStage(element,shop,shop,preload,animation)(1)
  const [old,actor] = art.children
  await old.load()
  const walk = renderStage(element,shop,kitchen,preload,animation)
  walk(0)
  const kitchenImage = art.children[1]
  await kitchenImage.load()
  walk(320/1120)
  assert.equal(Reflect.get(art.style,'--adv-blackout'),'1')
  assert.deepEqual(art.children,[kitchenImage,actor])
  walk(719/1120)
  assert.deepEqual(jumps,[])
  walk(721/1120)
  walk(.9)
  walk(1)
  assert.deepEqual(jumps,['maple'])
  assert.ok(poses.every(v=>v===24))
  assert.equal(actor.style.opacity,'1')
  renderStage(element,shop,kitchen,preload,animation)(1)
  assert.deepEqual(jumps,['maple'])
  assert.deepEqual(art.children,[kitchenImage,actor])
})

test('过门遇到迟图或解码失败时守住黑点，旧景不会在亮起时闪回', async t => {
  const {art, element, preload} = fakeStage(t)
  const a = page('a',[])
  const b: Page = {...page('b',[]),background:'/b.png',transition:'door'}
  renderStage(element,a,a,preload)(1)
  const home = art.children[0]
  await home.load()
  const door = renderStage(element,a,b,preload)
  door(0)
  const failed = art.children[1]
  await failed.fail()
  door(319/720)
  assert.deepEqual(art.children,[home,failed])
  door(320/720)
  assert.deepEqual(art.children,[failed])
  door(1)
  const retry = renderStage(element,a,b,preload)
  retry(.1)
  assert.equal(art.children[0],home)
  const late = art.children[1]
  assert.notEqual(late,failed)
  retry(.8)
  assert.deepEqual(art.children,[late])
  retry(1)
  await late.load()
  assert.equal(late.style.opacity,'1')
  assert.equal(Reflect.get(art.style,'--adv-blackout'),'0')
})

test('叠化涉及私图先撤旧图，从底色显现，同图续页复用，迟到结果不能覆盖返回页', async t => {
  const {art, element, preload} = fakeStage(t)
  const a = page('a',[])
  const b: Page = {...page('b',[]),background:'/api/adv/0193210b-abcd-7001-8000-000000000001',transition:'gradual'}
  const c: Page = {...b,id:'c',background:'/api/adv/0193210b-abcd-7001-8000-000000000002',transition:'light'}
  renderStage(element,a,a,preload)(1)
  const home = art.children[0]
  await home.load()
  const dawn = renderStage(element,a,b,preload)
  dawn(0)
  const first = art.children[0]
  assert.equal(art.children.length,1)
  assert.notEqual(first,home)
  await first.load()
  dawn(.5)
  assert.equal(first.style.opacity,'0.5')
  dawn(1)
  renderStage(element,b,{...b,id:'b2',transition:null},preload)(1)
  assert.deepEqual(art.children,[first])
  renderStage(element,b,c,preload)(.5)
  const late = art.children[0]
  assert.deepEqual(art.children,[late])
  assert.notEqual(late,first)
  const back = renderStage(element,c,{...a,transition:'gradual'},preload)
  back(.5)
  await late.load()
  assert.deepEqual(art.children,[home])
  assert.equal(home.style.opacity,'0.5')
  back(1)
  assert.equal(home.style.opacity,'1')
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

const basePose = (): PoseState => ({playerNear:null,nearPlayer:[],facing:null,leaning:[],pan:0})
function move(op: Move['op'],who:string,to:string|null=null,side:Move['side']='auto',evidence='早上好'): Move {
  return {p:1,op,who,to,side,evidence}
}
function staged(before:Page|undefined, cast:Record<string,number>, cue:NonNullable<Page['cue']>, moves:Move[], change:Partial<PoseState>={}, lens?: number):Page {
  const entries=Object.entries(cast)
  const start=before?.staging?.state??basePose()
  const staging={before:before?.actors.map(a=>a.id)??[],moves,start,state:{...start,...change},lens:lens ?? (entries.length?1:0)}
  const raw={...page('story',entries.map(([id,x])=>actor(id,x))),
    camera:entries.length===0?'empty':entries.length>2?'group':'normal',cue,action:null,staging}
  return readStory({title:'试镜',pages:[raw]},base).pages[0]
}

test('实进退不透明且让位单调，离开不补位；同侧交接先出后入', t=>{
  const solo=staged(undefined,{maple:50},'cut',[])
  const pair=staged(solo,{maple:31,cinnamon:69},'enter',[move('enter','cinnamon',null,'right')])
  const exit=staged(pair,{maple:31},'exit',[move('exit','cinnamon')])
  const plan=choreography(solo,pair)!
  assert.equal(plan.sample('maple',260).x,50)
  let x=50
  for(let ms=0;ms<=plan.duration;ms+=5){
    const stayed=plan.sample('maple',ms),guest=plan.sample('cinnamon',ms)
    assert(stayed.x<=x&&stayed.x>=31)
    assert.equal(stayed.opacity,1)
    assert.equal(guest.opacity,1)
    assert.equal(guest.pan,0)
    x=stayed.x
  }
  assert.equal(x,31)
  assert.equal(plan.sample('cinnamon',0).path,1)
  assert.equal(plan.sample('cinnamon',plan.duration).path,0)
  assert(plan.sample('maple',670).dip>.6)
  const out=choreography(pair,exit)!
  assert.equal(out.sample('maple',out.duration).x,31)
  assert.equal(out.sample('cinnamon',out.duration).path,1)
  const handoff=staged(pair,{maple:31,vanilla:69},'exchange',[move('exit','cinnamon'),move('enter','vanilla')])
  const exchange=choreography(pair,handoff)!
  assert.equal(exchange.sample('vanilla',1400).path,1)
  assert.equal(exchange.sample('cinnamon',1700).path,1)
  const {art,element,preload}=fakeStage(t)
  const paint=renderStage(element,pair,handoff,preload)
  paint(.3)
  assert.equal(art.children.filter(a=>a.dataset.actor).length,3)
  paint(1)
  assert.equal(art.children.filter(a=>a.dataset.actor).length,2)
  assert(!art.children.some(a=>a.dataset.actor==='cinnamon'))
})

test('换位有前后通道，欠身和解除俯身只撤回姿态，快速补完与重播落点一致',()=>{
  const group=staged(undefined,{maple:22,cinnamon:50,vanilla:78},'cut',[])
  const swapped=staged(group,{cinnamon:22,maple:50,vanilla:78},'hold',[move('swap','maple','cinnamon')])
  const plan=choreography(group,swapped)!
  assert(plan.sample('maple',500).layer>plan.sample('cinnamon',500).layer)
  assert.equal(plan.sample('vanilla',500).x,78)
  assert.equal(plan.sample('maple',0).x,22)
  assert.equal(plan.sample('maple',plan.duration).x,50)
  const cast={cinnamon:22,maple:61,vanilla:78}
  const joined=staged(swapped,cast,'hold',[move('join','maple','vanilla')])
  const join=choreography(swapped,joined)!
  assert.equal(join.sample('maple',join.duration).x,61)
  const bow=staged(joined,cast,'hold',[move('bow','maple','玩家')])
  const pose=choreography(joined,bow)!
  assert(pose.sample('maple',520).pose.body_UD!>0)
  assert.equal(pose.sample('maple',pose.duration).x,61)
  assert.deepEqual(pose.sample('maple',pose.duration).pose,{})
  const lean=staged(bow,cast,'hold',[move('lean_hold','maple','物件')],{leaning:[{id:'maple',dir:-1}]})
  const up=staged(lean,cast,'hold',[move('straighten','maple')],{leaning:[]})
  assert(choreography(lean,lean)!.sample('maple',0).pose.body_UD!>0)
  const rise=choreography(lean,up)!
  assert.deepEqual(rise.sample('maple',rise.duration).pose,{})
  assert.deepEqual(plan.sample('maple',500),choreography(group,swapped)!.sample('maple',500))
})

test('玩家和人物走近的最终目标相同，只有玩家带动旁人及背景，转头时共享水平位移',()=>{
  const cast={maple:31,cinnamon:69}
  const pair=staged(undefined,cast,'cut',[])
  const actorNear=staged(pair,cast,'hold',[move('toward','cinnamon','玩家')],{nearPlayer:['cinnamon']})
  const playerNear=staged(pair,cast,'hold',[move('toward','玩家','cinnamon')],{playerNear:'cinnamon'})
  const walk=choreography(pair,actorNear)!,camera=choreography(pair,playerNear)!
  assert.equal(walk.duration,960)
  assert.equal(walk.sample('cinnamon',walk.duration).scale,camera.sample('cinnamon',camera.duration).scale)
  assert.equal(walk.sample('maple',walk.duration).scale,1)
  assert(camera.sample('maple',camera.duration).scale>1)
  assert.equal(walk.view(walk.duration).zoom,0)
  assert.equal(camera.view(camera.duration).zoom,1)
  const look=staged(actorNear,cast,'hold',[move('turn','玩家','maple','left')],{facing:'maple',pan:8})
  const turn=choreography(actorNear,look)!
  assert.equal(turn.sample('maple',310).pan,turn.view(310).pan)
  assert(turn.sample('cinnamon',310).layer>turn.sample('maple',310).layer)
  assert.equal(choreography(look,look)!.sample('maple',0).pan,8)
  assert.throws(()=>staged(pair,cast,'hold',[move('back','cinnamon','玩家')]))
  assert.throws(()=>staged(pair,cast,'hold',[],{nearPlayer:['maple']}))
  assert.throws(()=>staged(pair,cast,'hold',[move('join','maple','maple')]))
})

test('切组先退后显，未改位置的共同人物不消失，历史首帧直接显示',()=>{
  const pair=staged(undefined,{maple:31,cinnamon:69},'cut',[])
  const next=staged(pair,{maple:31,vanilla:69},'cut',[])
  const cut=choreography(pair,next)!
  assert.equal(cut.duration,3000)
  for(let ms=0;ms<=3000;ms+=10){
    assert.equal(cut.sample('maple',ms).opacity,1)
    assert.equal(cut.sample('cinnamon',ms).opacity*cut.sample('vanilla',ms).opacity,0)
  }
  assert.equal(choreography(next,next)!.duration,0)
  assert.equal(choreography(next,next)!.sample('vanilla',0).opacity,1)
})

test('同一演员替换图源按同一时钟交叉淡化，跨组共同人物不重复建立',t=>{
  const from=staged(undefined,{maple:50},'cut',[])
  const to=staged(from,{maple:50},'hold',[])
  to.actors[0].src=base+'assets/new.png'
  const {element,art,preload}=fakeStage(t)
  renderStage(element,from,from,preload)(1)
  const first=art.children.find(a=>a.dataset.actor==='maple')!
  const paint=renderStage(element,from,to,preload)
  paint(.5)
  assert.equal(first.style.opacity,'0.5')
  assert.equal(art.children.at(-1)?.style.opacity,'0.5')
  paint(1)
  assert(!art.children.includes(first))
  assert.equal(art.children.at(-1)?.style.opacity,'1')
})

test('enter_toward 连续斜线入镜与三种前移路径区分：已在场原地走近、斜线入镜、无入场先淡入后走近',()=>{
  const solo=staged(undefined,{maple:50},'cut',[])
  // Case 2: enter_toward continuous ~1000-1100ms diagonal entry
  const diagPage=staged(solo,{maple:31,cinnamon:69},'enter',[move('enter_toward','cinnamon','玩家','right')],{nearPlayer:['cinnamon']})
  const diag=choreography(solo,diagPage)!
  assert.equal(diag.first,false)
  assert(diag.duration>=1100&&diag.duration<=1350,`expected ~1200ms, got ${diag.duration}`)
  for(let ms=0;ms<=diag.duration;ms+=25){
    assert.equal(diag.sample('cinnamon',ms).opacity,1)
  }
  const at0=diag.sample('cinnamon',0)
  assert.equal(at0.path,1)
  assert.equal(at0.scale,1)
  assert.equal(at0.dip,0)
  assert.equal(at0.layer,-1)
  const at250=diag.sample('cinnamon',250)
  assert(at250.path>0&&at250.path<1)
  assert(at250.layer<0&&at250.layer<diag.sample('maple',250).layer)
  const atMid=diag.sample('cinnamon',Math.round(diag.duration*0.58))
  assert(atMid.path>0&&atMid.path<1)
  assert(atMid.scale>1&&atMid.scale<1.4)
  assert(atMid.layer>0&&atMid.layer>diag.sample('maple',Math.round(diag.duration*0.58)).layer)
  assert(atMid.dip>0)
  const atEnd=diag.sample('cinnamon',diag.duration)
  assert.equal(atEnd.path,0)
  assert.equal(atEnd.scale,1.4)
  assert.equal(atEnd.dip,0)
  assert(atEnd.layer>0)

  // Case 1: already in before + toward -> 960ms in-place approach
  const inPlacePage=staged(solo,{maple:50},'hold',[move('toward','maple','玩家')],{nearPlayer:['maple']})
  const inPlace=choreography(solo,inPlacePage)!
  assert.equal(inPlace.duration,960)
  assert.equal(inPlace.sample('maple',0).path,0)
  assert.equal(inPlace.sample('maple',480).opacity,1)
  assert(inPlace.sample('maple',480).scale>1&&inPlace.sample('maple',480).scale<1.4)
  assert.equal(inPlace.sample('maple',960).scale,1.4)

  // Case 3: not in before + toward without enter/enter_toward -> 3000ms cut fade then 960ms approach
  const cutApproachPage=staged(solo,{cinnamon:50},'cut',[move('toward','cinnamon','玩家')],{nearPlayer:['cinnamon']})
  const cutApproach=choreography(solo,cutApproachPage)!
  assert.equal(cutApproach.duration,3960)
  assert.equal(cutApproach.sample('cinnamon',1500).opacity,0)
  assert(cutApproach.sample('cinnamon',2250).opacity>0&&cutApproach.sample('cinnamon',2250).opacity<1)
  assert.equal(cutApproach.sample('cinnamon',3000).scale,1)
  assert.equal(cutApproach.sample('cinnamon',3960).scale,1.4)

  // enter + toward for same actor with distinct non-overlapping evidence stays allowed and sequential
  const seqPage=staged(solo,{maple:31,cinnamon:69},'enter',[
    move('enter','cinnamon',null,'right','推门进来'),
    move('toward','cinnamon','玩家','auto','走到桌前')
  ],{nearPlayer:['cinnamon']})
  const seq=choreography(solo,seqPage)!
  const enterOnly=choreography(solo,staged(solo,{maple:31,cinnamon:69},'enter',[move('enter','cinnamon',null,'right','推门进来')]))!
  assert.equal(seq.duration,enterOnly.duration+960)
  assert.equal(seq.sample('cinnamon',enterOnly.duration).path,0)
  assert.equal(seq.sample('cinnamon',enterOnly.duration).scale,1)
  assert.equal(seq.sample('cinnamon',seq.duration).scale,1.4)
})

test('开场页或无分镜空页后首帧正常播放入场，oldFade 结束前不触发入场碰撞且让位跟随最早入场者',()=>{
  const opening: Page = {...page('0-0',[]), turn:0, camera:undefined, cue:undefined, action:undefined}
  const firstEnter=staged(undefined,{vanilla:50},'enter',[move('enter','vanilla',null,'right')])
  const enterPlan=choreography(opening,firstEnter)!
  assert.equal(enterPlan.first,false)
  assert(enterPlan.duration>=1850&&enterPlan.duration<=2050,`solo center enter duration ${enterPlan.duration}`)
  assert.equal(enterPlan.sample('vanilla',0).path,1)
  assert.equal(enterPlan.sample('vanilla',enterPlan.duration).path,0)
  // Steady walk-in speed with zero sprint spike: max step per 10% interval stays <= 0.14
  for(let k=0;k<10;k++){
    const p0=enterPlan.sample('vanilla',Math.round(enterPlan.duration*k/10)).path
    const p1=enterPlan.sample('vanilla',Math.round(enterPlan.duration*(k+1)/10)).path
    assert(p0-p1<=0.14,`step ${k} too fast: ${p0-p1}`)
  }

  const firstDiag=staged(undefined,{vanilla:50},'enter',[move('enter_toward','vanilla','玩家','right')],{nearPlayer:['vanilla']})
  const diagPlan=choreography(opening,firstDiag)!
  assert.equal(diagPlan.first,false)
  assert(diagPlan.duration>=1300&&diagPlan.duration<=1500,`solo enter_toward duration ${diagPlan.duration}`)
  assert.equal(diagPlan.sample('vanilla',0).path,1)
  assert.equal(diagPlan.sample('vanilla',diagPlan.duration).scale,1.4)

  // oldFade (maple removed without exit) + enter (vanilla): vanilla waits until outEnd (1500ms)
  const beforeFade=staged(undefined,{maple:50},'cut',[])
  const fadeAndEnter=staged(beforeFade,{vanilla:69},'enter',[move('enter','vanilla',null,'right')])
  const fadePlan=choreography(beforeFade,fadeAndEnter)!
  assert.equal(fadePlan.sample('vanilla',0).path,1)
  assert.equal(fadePlan.sample('vanilla',1490).path,1)
  assert(fadePlan.sample('maple',750).opacity>0&&fadePlan.sample('maple',750).opacity<1)
  assert.equal(fadePlan.sample('maple',1500).opacity,0)
  assert(fadePlan.sample('vanilla',1800).path<1)
  assert.equal(fadePlan.sample('vanilla',fadePlan.duration).path,0)

  // Two enters where enters[0] waits for same-side exit and enters[1] enters opposite side earlier:
  // staying actor (maple) begins moving relative to firstArrive, not enters[0].
  const trio=staged(undefined,{azuki:20,maple:50},'cut',[],{},2)
  const swapSides=staged(trio,{chocola:20,maple:45,vanilla:80},'exchange',[
    move('exit','azuki',null,'left','退出'),
    move('enter','chocola',null,'left','左入'),
    move('enter','vanilla',null,'right','右入')
  ],{},2)
  const sidePlan=choreography(trio,swapSides)!
  assert.equal(sidePlan.sample('chocola',1200).path,1)
  assert(sidePlan.sample('vanilla',500).path<1)
  assert(sidePlan.sample('maple',700).x<50)
})

test('进退、让位、换位、转头与姿态时长按跨度自适应，消除瞬缩与空等',()=>{
  // Longer enter distance takes longer than short edge entry
  const empty=staged(undefined,{},'hold',[])
  const shortEnter=choreography(empty,staged(empty,{maple:85},'enter',[move('enter','maple',null,'right')],{},4))!
  const longEnter=choreography(empty,staged(empty,{maple:50},'enter',[move('enter','maple',null,'right')],{},1))!
  assert(longEnter.duration>shortEnter.duration+250)

  // Close exit unwinds depth smoothly over ~420ms instead of 160ms instant shrink
  const soloBase=staged(undefined,{maple:50},'cut',[],{},1)
  const nearBase=staged(soloBase,{maple:50},'hold',[move('toward','maple','玩家')],{nearPlayer:['maple']},1)
  const closeOut=choreography(nearBase,staged(nearBase,{},'exit',[move('exit','maple',null,'right')],{nearPlayer:[]},0))!
  const at200=closeOut.sample('maple',200)
  assert.equal(at200.path,0)
  const at210=closeOut.sample('maple',210)
  assert(at210.scale>1.15&&at210.scale<1.25,`expected smooth mid-unwind at 210ms, got ${at210.scale}`)
  assert(at210.path>0&&at210.path<0.01)
  assert(at210.layer>0)
  assert.equal(closeOut.sample('maple',closeOut.duration).path,1)
  assert.equal(closeOut.sample('maple',closeOut.duration).scale,1)

  // Wide swap takes longer than narrow swap
  const wideGroup=staged(undefined,{maple:10,cinnamon:50,vanilla:90},'cut',[],{},3)
  const wideSwap=choreography(wideGroup,staged(wideGroup,{vanilla:10,cinnamon:50,maple:90},'hold',[move('swap','maple','vanilla')],{},3))!
  const narrowGroup=staged(undefined,{maple:40,cinnamon:52,vanilla:64},'cut',[],{},3)
  const narrowSwap=choreography(narrowGroup,staged(narrowGroup,{cinnamon:40,maple:52,vanilla:64},'hold',[move('swap','maple','cinnamon')],{},3))!
  assert(wideSwap.duration>narrowSwap.duration+400)

  // Wide 16cqw turn sweep takes longer than 8cqw turn and has no dead tail
  const pair=staged(undefined,{maple:31,cinnamon:69},'cut',[],{},2)
  const leftTurn=staged(pair,{maple:31,cinnamon:69},'hold',[move('turn','玩家','maple','left')],{facing:'maple',pan:8},2)
  const rightTurn=staged(leftTurn,{maple:31,cinnamon:69},'hold',[move('turn','玩家','cinnamon','right')],{facing:'cinnamon',pan:-8},2)
  const backTurn=staged(leftTurn,{maple:31,cinnamon:69},'hold',[move('turn_back','玩家','maple')],{facing:null,pan:0},2)
  const widePlan=choreography(leftTurn,rightTurn)!, halfPlan=choreography(leftTurn,backTurn)!
  assert(widePlan.duration>halfPlan.duration)
  assert(Math.abs(widePlan.view(widePlan.duration-10).pan-(-8))>0)
  assert.equal(widePlan.view(widePlan.duration).pan,-8)

  // lean_hold / straighten use full duration with zero dead tail
  const holdPlan=choreography(pair,staged(pair,{maple:31,cinnamon:69},'hold',[move('lean_hold','maple','cinnamon')],{leaning:[{id:'maple',dir:1}]},2))!
  assert.equal(holdPlan.duration,720)
  assert(holdPlan.sample('maple',680).pose.body_UD!<24)
  assert.equal(holdPlan.sample('maple',720).pose.body_UD,24)
})

test('外侧无穿越进退保持 groupLayer 不在落地瞬间弹层，真正穿越留场者时仍从后方经过',()=>{
  // Outer-edge entry (like fraise entering at x=94 from right beside cinnamon at x=80):
  // never crosses a staying actor, so layer stays 0 throughout (no sudden pop at t=1).
  const five=staged(undefined,{chocola:10,vanilla:30,azuki:50,coconut:70,cinnamon:90},'cut',[],{},5)
  const six=staged(five,{chocola:10,vanilla:30,azuki:50,coconut:66,cinnamon:80,fraise:94},'enter',[move('enter','fraise',null,'auto')],{},6)
  const enterPlan=choreography(five,six)!
  for(let ms=0;ms<=enterPlan.duration;ms+=50){
    assert.equal(enterPlan.sample('fraise',ms).layer,0,`fraise should not pop behind/front at ${ms}ms`)
  }
  // Outer-edge exit (fraise leaving right from x=94): stays layer 0 throughout (no frame-1 pop behind cinnamon).
  const backToFive=staged(six,{chocola:10,vanilla:30,azuki:50,coconut:66,cinnamon:80},'exit',[move('exit','fraise',null,'right')],{},6)
  const exitPlan=choreography(six,backToFive)!
  for(let ms=0;ms<=exitPlan.duration;ms+=50){
    assert.equal(exitPlan.sample('fraise',ms).layer,0,`fraise exit should stay layer 0 at ${ms}ms`)
  }
  // Crossing entry (entering from right to x=25 while cinnamon stays at x=80): passes behind cinnamon while crossing.
  const rightStay=staged(undefined,{cinnamon:80},'cut',[],{},2)
  const crossIn=staged(rightStay,{maple:25,cinnamon:80},'enter',[move('enter','maple',null,'right')],{},2)
  const crossPlan=choreography(rightStay,crossIn)!
  assert.equal(crossPlan.sample('maple',0).layer,-1)
  assert.equal(crossPlan.sample('maple',Math.round(crossPlan.duration*0.2)).layer,-1)
  assert.equal(crossPlan.sample('maple',crossPlan.duration).layer,0)

  // Tight crowd crossing (gap=12cqw, entering from right to x=69 past cinnamon at x=81):
  // switches back to layer 0 during final step and must finish at layer 0 (never stuck at -1).
  const tightStay=staged(undefined,{cinnamon:81},'cut',[],{},8)
  const tightIn=staged(tightStay,{maple:69,cinnamon:81},'enter',[move('enter','maple',null,'right')],{},8)
  const tightPlan=choreography(tightStay,tightIn)!
  assert.equal(tightPlan.sample('maple',0).layer,-1)
  assert.equal(tightPlan.sample('maple',tightPlan.duration).layer,0)
})

test('lean_hold 保留朝向不跨中线翻转，起身和带倾身退场沿原朝向回正',()=>{
  const cast={vanilla:20,maple:31}
  const base=staged(undefined,cast,'cut',[],{},2)
  const hold=staged(base,cast,'hold',[move('lean_hold','maple','vanilla')],{leaning:[{id:'maple',dir:-1}]},2)
  const holdPlan=choreography(base,hold)!
  assert(holdPlan.sample('maple',holdPlan.duration).pose.body_slant!<0)
  assert(holdPlan.sample('maple',holdPlan.duration).pose.head_LR!<0)
  assert(holdPlan.sample('maple',holdPlan.duration).tilt<0)

  // Next page with no gesture: maple is at x=31 (< 50) but must keep dir=-1 without flipping to +1
  const stay=staged(hold,cast,'hold',[],{},2)
  const staySample=choreography(hold,stay)!.sample('maple',0)
  assert(staySample.pose.body_slant!<0)
  assert(staySample.pose.head_LR!<0)
  assert(staySample.tilt<0)

  // Straightening must unwind from dir=-1 cleanly
  const rise=staged(stay,cast,'hold',[move('straighten','maple')],{leaning:[]},2)
  const risePlan=choreography(stay,rise)!
  const midRise=risePlan.sample('maple',250)
  assert(midRise.pose.body_slant!<0)
  assert(midRise.pose.head_LR!<0)
  assert.deepEqual(risePlan.sample('maple',risePlan.duration).pose,{})

  // Exiting while leaning smoothly unwinds lean during exit
  const leaving=staged(stay,{vanilla:20},'exit',[move('exit','maple',null,'right')],{leaning:[]},2)
  const leavePlan=choreography(stay,leaving)!
  assert(leavePlan.sample('maple',0).pose.body_UD!>0)
  assert(leavePlan.sample('maple',210).pose.body_UD!>0&&leavePlan.sample('maple',210).pose.body_UD!<24)
  assert.deepEqual(leavePlan.sample('maple',450).pose,{})
})

test('六人合影按 groupLayer 排序且退场不跳高度，背景过渡同步或清理变换，首次绘制先送 pose 再 sync',async t=>{
  const {art,element,preload}=fakeStage(t)
  const ids=['chocola','vanilla','azuki','maple','cinnamon','coconut']
  const six=staged(undefined,Object.fromEntries(ids.map((id,i)=>[id,10+i*16])),'cut',[],{},6)
  const five=staged(six,Object.fromEntries(ids.slice(1).map((id,i)=>[id,10+(i+1)*16])),'exit',[move('exit','chocola',null,'left')],{},6)
  renderStage(element,six,six,preload)(1)
  const actorMap=()=>new Map(art.children.filter(el=>el.dataset.actor).map(el=>[el.dataset.actor,el]))
  const beforeMap=actorMap()
  for(const id of ids){
    const el=beforeMap.get(id)!
    assert.equal(el.style.translate,'')
    assert.equal(el.style.zIndex,String(200+layoutFixture.actors.find(a=>a.id===id)!.groupLayer))
  }
  const paintExit=renderStage(element,six,five,preload)
  paintExit(1)
  const afterMap=actorMap()
  for(const id of ids.slice(1)){
    const el=afterMap.get(id)!
    assert.equal(el.style.translate,'')
    assert.equal(el.style.zIndex,beforeMap.get(id)!.style.zIndex)
  }

  // Background transform applies to both bg and from on staged pages, and clears on unstaged pages
  const bgA: Page = {...staged(undefined,{maple:50},'cut',[]),background:'/a.png'}
  const bgB: Page = {...staged(bgA,{maple:50},'hold',[move('turn','玩家','maple','left')],{facing:'maple',pan:8}),background:'/b.png',motion:'fade'}
  renderStage(element,bgA,bgA,preload)(1)
  const firstBg=art.children.find(el=>el.classList.contains('adv-bg'))!
  await firstBg.load()
  const cross=renderStage(element,bgA,bgB,preload)
  cross(0.5)
  const outBg=art.children.find(el=>el.classList.contains('adv-out'))!
  const inBg=art.children.find(el=>el.classList.contains('adv-bg')&&!el.classList.contains('adv-out'))!
  assert.equal(outBg,firstBg)
  assert.equal(outBg.style.transformOrigin,'50% 28%')
  assert.equal(outBg.style.transform,inBg.style.transform)
  assert.match(outBg.style.transform,/^translateX\([\d.]+cqw\) scale\(1\.17\)$/)
  await inBg.load()
  cross(1)
  const unstaged: Page = {...page('plain',[]),background:'/c.png',motion:'fade',camera:'empty',cue:'cut',action:null}
  const clear=renderStage(element,bgB,unstaged,preload)
  clear(0.5)
  const plainOut=art.children.find(el=>el.classList.contains('adv-out'))!
  assert.equal(plainOut,inBg)
  assert.equal(plainOut.style.transform,'')
  assert.equal(plainOut.style.transformOrigin,'')

  // animation.pose and --body-pitch must be applied BEFORE animation.sync on first paint
  const events: string[] = []
  let pitchAtSync = ''
  const leanStart=staged(undefined,{maple:61},'cut',[])
  const leanPage=staged(leanStart,{maple:61},'hold',[move('lean_hold','maple','物件')],{leaning:[{id:'maple',dir:-1}]})
  const mockIdle: IdleStage = {
    ...noLift,
    canPresent:()=>true,
    actor(_id,img){ return img },
    expression() {}, mouth:()=>false, silence() {}, prepare() {}, prune() {}, wake() {}, destroy() {},
    pose(id,p){ events.push(`pose:${id}:${p?.body_UD ?? 0}`) },
    sync(){
      const node=art.children.find(el=>el.dataset.actor==='maple')!
      pitchAtSync=String(Reflect.get(node.style,'--body-pitch') ?? '')
      events.push('sync')
    }
  }
  renderStage(element,leanPage,leanPage,preload,mockIdle)(0)
  assert.equal(events[0],'pose:maple:24')
  assert.equal(events[1],'sync')
  assert.equal(pitchAtSync,'-13deg')
})

test('staging 校验拒绝同页冲突、重叠 swap、非法 enter_toward、坏 leaning、孤立代理项和非空空镜末态',()=>{
  const cast={maple:25,cinnamon:50,vanilla:75}
  const trio=staged(undefined,cast,'cut',[],{},3)
  const pair=staged(undefined,{maple:30,cinnamon:70},'cut',[],{},2)
  const leaning=staged(pair,{maple:30,cinnamon:70},'hold',[move('lean_hold','maple','cinnamon')],{leaning:[{id:'maple',dir:1}]},2)

  // Valid empty frame clears non-empty start state
  const cleared=staged(leaning,{},'cut',[],{playerNear:null,nearPlayer:[],facing:null,pan:0,leaning:[]},0)
  assert.deepEqual(cleared.staging?.state,basePose())
  // Empty frame with non-empty end state rejected
  assert.throws(()=>staged(leaning,{},'cut',[],{leaning:[{id:'maple',dir:1}]},0),TypeError)
  assert.throws(()=>staged(leaning,{},'cut',[],{nearPlayer:['maple']},0),TypeError)

  // Valid enter_toward with bottom side
  assert.ok(staged(pair,{maple:25,cinnamon:50,vanilla:75},'enter',[move('enter_toward','vanilla','玩家','bottom')],{nearPlayer:['vanilla']},3))

  // Same-page conflict rejections
  const invalidCases: (() => unknown)[] = [
    () => staged(pair,{maple:30,cinnamon:70},'hold',[move('turn','玩家','maple','left','看左'),move('turn_back','玩家','maple','auto','回头')],{}),
    () => staged(pair,{maple:30,cinnamon:70},'hold',[move('toward','maple','玩家','auto','走近'),move('back','maple','玩家','auto','退回')],{}),
    () => staged(pair,{maple:25,cinnamon:50,vanilla:75},'enter',[move('enter','vanilla',null,'right','进门'),move('enter_toward','vanilla','玩家','right','走来')],{nearPlayer:['vanilla']}),
    () => staged(pair,{maple:25,cinnamon:50,vanilla:75},'enter',[move('enter_toward','vanilla','玩家','right','进门'),move('toward','vanilla','玩家','auto','凑近')],{nearPlayer:['vanilla']}),
    () => staged(pair,{maple:25,cinnamon:50,vanilla:75},'enter',[move('enter_toward','vanilla','玩家','right','进门'),move('back','vanilla','玩家','auto','后退')],{}),
    () => staged(pair,{maple:30,cinnamon:70},'hold',[move('lean','maple','玩家','auto','探身'),move('bow','maple','玩家','auto','鞠躬')],{}),
    () => staged(leaning,{maple:30,cinnamon:70},'hold',[move('straighten','maple',null,'auto','起身'),move('lean','maple','玩家','auto','再探')],{leaning:[]}),
    () => staged(trio,{cinnamon:25,vanilla:50,maple:75},'hold',[move('swap','maple','cinnamon','auto','换位一'),move('swap','cinnamon','vanilla','auto','换位二')],{},3),
    () => staged(trio,{cinnamon:25,vanilla:50,maple:75},'hold',[move('swap','maple','cinnamon','auto','换位一'),move('swap','vanilla','cinnamon','auto','换位二')],{},3),
    () => staged(trio,{cinnamon:25,vanilla:50,maple:75},'hold',[move('swap','maple','cinnamon','auto','换位一'),move('swap','vanilla','maple','auto','换位二')],{},3),
    () => staged(pair,{maple:25,cinnamon:50,vanilla:75},'enter',[move('enter','vanilla',null,'right','推门进来'),move('toward','vanilla','玩家','auto','推门')],{nearPlayer:['vanilla']}),
    () => staged(pair,{maple:30,cinnamon:70},'enter',[move('enter_toward','maple','玩家','right')],{nearPlayer:['maple']}),
    () => staged(pair,{maple:25,cinnamon:50,vanilla:75},'enter',[move('enter_toward','玩家','玩家','right')],{}),
    () => staged(pair,{maple:25,cinnamon:50,vanilla:75},'enter',[move('enter_toward','vanilla','maple','right')],{nearPlayer:['vanilla']}),
    () => staged(pair,{maple:30,cinnamon:70},'hold',[move('turn','玩家','maple','top')],{facing:'maple',pan:8}),
    () => staged(pair,{maple:30,cinnamon:70},'hold',[move('toward','maple','玩家','auto','坏\ud800词')],{nearPlayer:['maple']}),
    () => staged(pair,{maple:30,cinnamon:70},'hold',[move('lean_hold','maple','cinnamon')],{leaning:[{id:'maple',dir:-1}]})
  ]
  for(const fn of invalidCases) assert.throws(fn,TypeError)

  // Invalid leaning entry shapes
  for(const badLeaning of [
    ['maple'],
    [{id:'maple',dir:0}],
    [{id:'maple',dir:2}],
    [{id:'maple',dir:1,extra:true}],
    [{id:'maple',dir:1},{id:'maple',dir:-1}]
  ]){
    const raw={...page('bad',[actor('maple',30)]),camera:'normal',cue:'hold',action:null,
      staging:{before:['maple'],start:{...basePose(),leaning:badLeaning},state:{...basePose(),leaning:badLeaning},lens:1,moves:[]}}
    assert.throws(()=>readStory({title:'坏倾身',pages:[raw]},base),TypeError)
  }
})

test('长换光不伸长微跳、转头、走近，直切背景保留人物切组', () => {
  const cast = {maple: 31, cinnamon: 69}
  const first = staged(undefined, cast, 'cut', [])
  const next = staged(first, cast, 'hold', [
    move('turn', '玩家', 'maple', 'left'), move('toward', 'maple', '玩家')
  ], {pan: 8, facing: 'maple', nearPlayer: ['maple']})
  const lift = {...next, motion: 'step', action: 'lift'} as const
  const original = pageTiming(first, lift)
  const change = pageTiming(first, {...lift, background: base + 'rain.png', transition: 'gradual'})
  assert.equal(original.duration, 960)
  assert.equal(change.duration, 1600)
  for (const ms of [0, 200, 400, 620, 960]) {
    const a = original.sample(ms / original.duration)
    const b = change.sample(ms / change.duration)
    assert.equal(a.liftProgress, b.liftProgress)
    assert.deepEqual(original.plan!.sample('maple', a.ms), change.plan!.sample('maple', b.ms))
  }
  assert.equal(change.sample(.5).blend, .5)
  assert.equal(change.sample(.75).ms, 960)
  const other = staged(first, {maple: 31, vanilla: 69}, 'cut', [])
  const cut = pageTiming(first, {...other, background: base + 'reverse.png', transition: 'cut'})
  assert.equal(cut.duration, 3000)
  assert.equal(cut.sample(0).blend, 1)
})

test('整幕暗下时落到新构图，离场先于淡黑，入场和身体动作留到亮起后', () => {
  const first = staged(undefined, {maple: 31, cinnamon: 69}, 'cut', [])
  const next = staged(first, {maple: 41, vanilla: 59}, 'cut', [])
  const travel = pageTiming(first, {...next, background: base + 'home.png', transition: 'travel'})
  assert.equal(travel.duration, 1200)
  for (const ms of [0, 489, 490, 570, 1200]) {
    const arrived = ms >= 490
    const frame = travel.sample(ms / travel.duration)
    assert.equal(frame.target, arrived)
    assert.equal(travel.plan!.sample('maple', ms).x, arrived ? 41 : 31)
    assert.equal(travel.plan!.sample('maple', ms).opacity, 1)
    assert.equal(travel.plan!.sample('cinnamon', ms).opacity, Number(!arrived))
    assert.equal(travel.plan!.sample('vanilla', ms).opacity, Number(arrived))
  }
  const out = staged(first, {maple: 31}, 'exit', [move('exit', 'cinnamon')])
  const lead = choreography(first, out)!.duration
  const moves = staged(first, {maple: 31, vanilla: 69}, 'exchange', [
    move('exit', 'cinnamon'), move('enter', 'vanilla'), move('bow', 'maple')
  ])
  const door = pageTiming(first, {...moves, background: base + 'kitchen.png', transition: 'door'})
  assert.equal(door.sample(lead / door.duration).black, 0)
  assert.equal(door.plan!.sample('cinnamon', lead).path, 1)
  assert.equal(door.sample((lead + 320) / door.duration).black, 1)
  assert.equal(door.plan!.sample('vanilla', lead + 720).path, 1)
  assert(door.plan!.sample('vanilla', lead + 900).path < 1)
  assert(door.plan!.sample('maple', door.duration - 700).pitch > 0)
  assert.equal(door.plan!.sample('maple', door.duration).pitch, 0)
  const wider = staged(first, {cinnamon: 31, maple: 69, vanilla: 88}, 'cut',
    [move('swap', 'maple', 'cinnamon')], {}, 3)
  const swap = pageTiming(first, {...wider, background: base + 'hall.png', transition: 'travel'})
  assert.equal(swap.plan!.sample('maple', 1200).x, 31)
  const crossing = swap.plan!.sample('maple', 1750)
  assert(crossing.x > 31 && crossing.x < 69)
  assert.equal(swap.plan!.sample('maple', swap.duration).x, 69)
})

test('跳时的瞬显、姓名、表情和口型从亮起才开始，暂停冻结，微跳等到亮起结束', t => {
  const [night, day] = speechPages()
  const target = {...day, transition: 'skip', background: base + 'room.png'} as const
  const s = speechReader(t, [{...night, background: target.background}, target])
  const {reader, state, words, faces, samples, step} = s
  const line: boolean[] = []
  const lifts: string[] = []
  s.surface.onLineVisible = visible => line.push(visible)
  s.animation.startLift = id => { lifts.push(id); return false }
  reader.start(0, undefined, true)
  faces.length = 0
  reader.advance()
  for (const ms of [400, 450, 209]) {
    step(ms)
    const before = reader.bookmark().elapsed
    state.paused = true
    reader.wake()
    step(5000)
    state.paused = false
    reader.wake()
    assert.equal(reader.bookmark().elapsed, before)
    assert.equal(words.firstChild.text, '')
    assert.deepEqual(line, [true, false])
    assert.deepEqual(faces, [])
    assert.deepEqual(samples, [])
  }
  step(1)
  assert.equal(words.firstChild.text, pageText(target))
  assert.deepEqual(line, [true, false, true])
  assert.equal(faces.length, 2)
  step(150)
  assert.deepEqual(samples, [['chocola', mouthAt(plan(spokenLine).spans, 150)]])
  state.paused = true
  reader.wake()
  step(7000)
  state.paused = false
  reader.wake()
  step(789)
  assert.deepEqual(lifts, [])
  step(1)
  assert.deepEqual(lifts, ['vanilla'])
  step(400)
  assert(reader.bookmark().complete)
  reader.destroy()
})

test('淡出、全黑、淡入可分别补完，历史定位与减少动态效果均落到同一终态', t => {
  const a = page('night', [])
  const b = {...page('morning', []), speaker: null, transition: 'skip'} as const
  const {reader, words, step, state, element} = speechReader(t, [a, b])
  const mask = () => Reflect.get(element.style, '--adv-blackout')
  reader.start(0)
  reader.advance()
  for (const at of [370, 900, 1530]) {
    step(at)
    assert(Number(mask()) > 0)
    assert(!reader.bookmark().complete)
    reader.advance()
    assert(reader.bookmark().complete)
    assert.equal(mask(), '0')
    assert.equal(words.firstChild.text, b.text)
    reader.replay()
  }
  step(590)
  state.reduced = true
  reader.wake()
  assert.equal(mask(), '0')
  assert(reader.bookmark().complete)
  state.reduced = false
  reader.replay()
  step(440)
  reader.back()
  reader.goTo(1)
  assert(reader.bookmark().complete)
  assert.equal(mask(), '0')
  reader.destroy()
})

test('跳时不累计暗场中的打字时间，未亮起就回看也不触发表情', t => {
  const night = {...page('night', []), background: base + 'night.png'}
  const day = {...reactionPage('甲乙', '甲', '乙'), transition: 'skip'} as const
  const {reader, words, step, surface, faces} = speechReader(t, [night, day])
  surface.speed = () => 'normal'
  reader.start(0, undefined, true)
  reader.advance()
  step(900)
  reader.back()
  assert.equal(faces.length, 0)
  reader.advance()
  step(1060 + 46)
  assert.equal(words.firstChild.text, '')
  step(1)
  assert.equal(words.firstChild.text, '甲')
  assert(!faces.some(([, target]) => target === 'sad'))
  reader.destroy()
})

test('过门和回房保留旁白，回复页有转场时不提前补完，自动等到画面和阅读结束', t => {
  const first = page('night', [])
  for (const transition of ['door', 'travel'] as const) {
    const timing = pageTiming(first, {...page('next', []), speaker: null, transition})
    assert.equal(timing.lineStart, 0)
    assert(timing.reactionStart > 0)
  }
  const {reader, words, step, surface} = speechReader(t, [first])
  surface.speed = () => 'normal'
  reader.start(0, undefined, true)
  reader.append([
    {...page('input', []), origin: 'input', speaker: null, text: '[推门]', background: 'hall.png', transition: 'door'},
    {...page('next', []), speaker: null, text: '到了。', background: 'hall.png'}
  ], 'reply')
  reader.setAuto(true)
  assert.equal(words.firstChild.text, '推门')
  step(719)
  assert(!reader.bookmark().complete)
  step(1)
  assert(reader.bookmark().complete)
  step(1400 + 2 * 72 - 1)
  assert.equal(reader.current(), 'input')
  step(1)
  assert.equal(reader.current(), 'next')
  reader.destroy()
})

test('缺上一镜、重挂载、跟读跳页或跳到新回合时不在空画面重演旧镜', t => {
  const from = {...page('old', [actor('maple', 50)]), background: 'old.png'}
  const target = {...page('arrival', []), background: 'home.png', transition: 'travel'} as const
  const {reader, step, element} = speechReader(t, [from, target])
  const still = () => {
    assert(reader.bookmark().complete)
    assert.equal(Reflect.get(element.style, '--adv-blackout'), '0')
    assert(!Array.from(element.children).some(el => (el as HTMLElement).dataset.actor))
  }
  reader.start(1)
  still()
  reader.goTo(0)
  reader.advance()
  step(240)
  const mark = reader.bookmark()
  assert(!mark.complete)
  reader.start(1, mark)
  still()
  reader.goTo(0)
  reader.append([{...target, id: 'other', turn: 2, background: 'street.png'}])
  still()
  reader.goTo(0)
  reader.append([{...target, id: 'latest', turn: 3, background: 'street.png'}], 'retain')
  reader.latest()
  still()
  reader.destroy()
})

test('跳页落地后点重播仍按上一页重演转场与分镜，首张缺前页不虚构转场', async t => {
  const from = {...staged(undefined, {maple: 50}, 'cut', []), id: 'old', background: base + 'old.png', camera: 'normal' as const}
  const target: Page = {
    ...staged(from, {maple: 50, vanilla: 69}, 'enter', [move('enter', 'vanilla')]),
    id: 'arrival', background: base + 'home.png', camera: 'near', transition: 'travel'
  }
  const after: Page = {...staged(target, {maple: 50, vanilla: 69}, 'hold', []), id: 'after', background: base + 'street.png'}
  const {reader, step, element} = speechReader(t, [from, target, after])
  const mask = () => Number(Reflect.get(element.style, '--adv-blackout'))
  const loadVisible = async () => {
    for (const child of Array.from(element.children) as unknown as {load?: () => Promise<void>}[]) {
      await child.load?.()
    }
  }
  reader.start(2)
  await loadVisible()
  reader.goTo(1)
  await loadVisible()
  assert(reader.bookmark().complete)
  assert.equal(mask(), 0)
  // Explicit replay after a jump replays both the public background transition
  // and the page's staging choreography.
  reader.replay()
  assert(!reader.bookmark().complete)
  const bgs = Array.from(element.children).filter(el => el.classList.contains('adv-bg')) as HTMLElement[]
  assert.equal(bgs.length, 2)
  assert.equal(bgs[0].dataset.source, from.background)
  assert.equal(bgs[0].dataset.camera, 'normal')
  assert.equal(bgs[1].dataset.source, target.background)
  step(490)
  assert.equal(mask(), 1)
  step(710)
  assert.equal(mask(), 0)
  assert(!reader.bookmark().complete)
  const actorEl = Array.from(element.children).find(el => (el as HTMLElement).dataset.actor === 'vanilla') as HTMLElement
  assert.notEqual(actorEl.style.translate, '')
  reader.advance()
  assert(reader.bookmark().complete)
  reader.destroy()

  // Replaying from a private preceding page never resurrects the private background.
  const priv = {...from, id: 'priv', background: '/api/adv/0193210b-abcd-7001-8000-000000000001'}
  const pubTarget: Page = {...target, id: 'pub-arrival'}
  const s2 = speechReader(t, [priv, pubTarget])
  s2.reader.start(1)
  for (const child of Array.from(s2.element.children) as unknown as {load?: () => Promise<void>}[]) {
    await child.load?.()
  }
  s2.reader.replay()
  const pubBgs = Array.from(s2.element.children).filter(el => el.classList.contains('adv-bg')) as HTMLElement[]
  assert.equal(pubBgs.length, 1)
  assert.equal(pubBgs[0].dataset.source, pubTarget.background)
  s2.reader.destroy()

  // Replaying the first page in the window (no previous page) never invents a transition.
  const s3 = speechReader(t, [{...page('head', []), background: base + 'home.png', transition: 'travel'}])
  s3.reader.start(0)
  s3.reader.replay()
  assert(s3.reader.bookmark().complete)
  assert.equal(Reflect.get(s3.element.style, '--adv-blackout'), '0')
  s3.reader.destroy()
})

test('淡黑前半段重播保持旧图镜头，旧分镜叠加长渐变时离场只清理一次', async t => {
  const {art, element, preload} = fakeStage(t)
  const a: Page = {...page('a', [actor('vanilla', 50)]), background: '/a.png', camera: 'normal'}
  const b: Page = {...page('b', [actor('maple', 50)]), background: '/b.png', camera: 'near', cue: 'exit', motion: 'step', transition: 'travel'}
  renderStage(element, a, a, preload)(1)
  const imgA = art.children[0]
  await imgA.load()
  const travel = renderStage(element, a, b, preload)
  travel(0)
  const imgB = art.children[1]
  await imgB.load()
  travel(100 / 1600)
  assert.equal(imgB.style.opacity, '0')
  // Clearing lastPublic verifies displayed was captured before take mutated bg opacity.
  preload.lastPublic = undefined
  const midReplay = renderStage(element, a, b, preload)
  midReplay(0)
  assert.equal(art.children[0], imgA)
  assert.equal(imgA.dataset.camera, 'normal')
  assert.equal(art.children[1], imgB)

  let prunes = 0
  const animation: IdleStage = {
    ...noLift,
    actor(_id, img) { return img }, canPresent: () => true, pose() {},
    expression() {}, mouth: () => false, silence() {}, prepare() {}, sync() {},
    prune() { prunes++ }, wake() {}, destroy() {}
  }
  const gradualExit: Page = {...page('c', []), background: '/c.png', camera: 'empty', cue: 'exit', motion: 'step', transition: 'gradual'}
  renderStage(element, a, a, preload, animation)(1)
  const paint = renderStage(element, a, gradualExit, preload, animation)
  paint(400 / 1600)
  paint(800 / 1600)
  paint(1)
  assert.equal(prunes, 1)
})
