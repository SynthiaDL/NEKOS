import assert from 'node:assert/strict'
import { test } from 'node:test'
import { readFile } from 'node:fs/promises'
import { bindBackgrounds, type BackgroundChange } from './adv-backgrounds.ts'
import { preview, tour } from './adv-preview.ts'
import { bundle as buildWeb } from './build-web.ts'
import { checkPortraitCatalog } from './adv-portraits.ts'
import { installPortraits, portraitPack } from '../src/cli/repl/web/frontend/adv/portraits.ts'
import { historyPage } from '../src/cli/repl/web/frontend/boundary.ts'
import { readStory } from '../src/cli/repl/web/frontend/adv/story.ts'

function portraitFixture() {
  const lens = { anchorY:40, crop:450, maxHeightCqw:120, headroom:'standard' }
  return {
    expressions: {
      neutral:'still',
      labels:{still:'平常',cheer:'高兴'},
      overrides:{},
      eyes:{labels:{circle_eyes:'空心圆眼'},actors:{east:['circle_eyes']},overrides:{}}
    },
    canvas: { width:640, height:900 },
    motion: { enterCqw:3, exitCqw:4, liftCqh:1.2 },
    pair: { chinY:300, clearancePx:80 },
    headroom: { standard: { minPx:48, heightPct:3, addPx:18 } },
    lenses: { single:{...lens}, together:{...lens,anchorY:100}, near:{...lens,crop:375} },
    layouts: [{ positions:[50], lens:'single' }, { positions:[27,71], lens:'together' }],
    actors: [
      { id:'east', name:'东', aliases:['东边'], groupLayer:3, pairFrame:{anchorY:55,crop:410}, nearFrame:{anchorY:45,crop:325} },
      { id:'west', name:'西', aliases:[], groupLayer:1, pairFrame:{anchorY:70,crop:400},
        pairMaxHeightCqw:105, pairLeftPositions:[36,78] }
    ]
  }
}

test('取景由立绘元数据决定，双人共用较高取景和较小宽度上限，与左右顺序无关', () => {
  const catalog = checkPortraitCatalog(portraitFixture())
  const pack = portraitPack(catalog)
  assert.equal(pack.canvas.height,900)
  assert.equal(pack.motion.liftCqh,1.2)
  const pair = pack.shot('normal',catalog.actors)
  assert(pair)
  assert.deepEqual(pair,pack.shot('normal',catalog.actors.toReversed()))
  assert.deepEqual([pair.anchorY,pair.crop,pair.maxHeightCqw],[55,410,105])
  assert.equal(pack.shot('normal',[catalog.actors[0]])!.anchorY,40)
  const close = pack.shot('near',[catalog.actors[0]])!
  assert.deepEqual([close.anchorY,close.crop],[45,325])
  assert.equal(pack.shot('near',[catalog.actors[1]])!.crop,375)
  assert.equal(pack.shot(undefined,[{id:'guest'}]),undefined)
})

test('清单拒绝越界取景、重复身份、错配的站位和未经声明的样式', () => {
  const invalid: [(p: ReturnType<typeof portraitFixture>) => void, RegExp][] = [
    [p=>p.canvas.height=0,/canvas/],
    [p=>p.expressions.neutral='unknown',/expressions/],
    [p=>p.expressions.labels.cheer=' ',/labels/],
    [p=>p.expressions.labels.cheer='\ufeff高兴',/labels/],
    [p=>p.expressions.labels.cheer='高兴\ufeff',/labels/],
    [p=>p.expressions.labels.cheer='高\u2028兴',/labels/],
    [p=>p.expressions.labels.cheer='高\u2029兴',/labels/],
    [p=>p.expressions.labels.cheer='𠮷'.repeat(129),/labels/],
    [p=>{ for (let i = 0; i < 63; i++) (p.expressions.labels as Record<string, string>)['e' + i] = '说明' + i },/labels/],
    [p=>Object.assign(p.expressions.labels,{'bad id':'错误标识'}),/labels/],
    [p=>Reflect.deleteProperty(p.expressions,'overrides'),/overrides/],
    [p=>Object.assign(p.expressions.overrides,{ghost:{cheer:'别样高兴'}}),/overrides/],
    [p=>Object.assign(p.expressions.overrides,{east:{}}),/overrides/],
    [p=>Object.assign(p.expressions.overrides,{east:{missing:'未知表情'}}),/overrides/],
    [p=>Object.assign(p.expressions.overrides,{east:{cheer:'高兴'}}),/overrides/],
    [p=>Object.assign(p.expressions.overrides,{east:{cheer:' '}}),/overrides/],
    [p=>Object.assign(p.expressions.overrides,{east:{cheer:'\ufeff开心'}}),/overrides/],
    [p=>Object.assign(p.expressions.overrides,{east:{cheer:'开心\ufeff'}}),/overrides/],
    [p=>Object.assign(p.expressions.overrides,{east:{cheer:'开\u2028心'}}),/overrides/],
    [p=>Object.assign(p.expressions.overrides,{east:{cheer:'开\u2029心'}}),/overrides/],
    [p=>Object.assign(p.expressions.overrides,{east:{cheer:'𠮷'.repeat(129)}}),/overrides/],
    [p=>p.canvas.width=500000,/canvas/],
    [p=>p.actors[0].id='west',/actors.west/],
    [p=>p.actors[0].name='\ufeff东',/actors/],
    [p=>p.actors[0].name='\u0085东',/east.name/],
    [p=>p.actors[0].name='东\x00边',/east.name/],
    [p=>p.actors[0].name='东\u2028边',/actors/],
    [p=>p.actors[1].aliases=['西\ufeff'],/actors/],
    [p=>p.actors[1].aliases=['西\u0085边'],/west.name/],
    [p=>p.actors[1].aliases=['东边'],/west.name/],
    [p=>p.actors[0].nearFrame!.crop=900,/east.nearFrame/],
    [p=>p.actors[0].nearFrame!.crop=0,/crop/],
    [p=>p.actors[1].pairFrame.anchorY=119,/west.pairFrame/],
    [p=>p.actors[1].pairMaxHeightCqw=125,/west.pairMaxHeightCqw/],
    [p=>p.actors[1].pairLeftPositions=[48,38],/west.pairLeftPositions/],
    [p=>Object.assign(p.actors[1],{style:'opacity:0'}),/additional properties/],
    [p=>p.layouts[1].positions=[30],/positions/],
    [p=>p.layouts[1].lens='absent',/lens/],
    [p=>p.lenses.near.crop=890,/near/],
    [p=>p.lenses.single.headroom='hidden',/headroom/],
    [p=>p.pair.chinY=100,/chinY/],
    [p=>Reflect.deleteProperty(p.motion,'liftCqh'),/liftCqh/]
  ]
  for (const [change,reason] of invalid) {
    const data = portraitFixture()
    change(data)
    assert.throws(()=>checkPortraitCatalog(data), reason)
  }
  const maxCatalog = portraitFixture()
  maxCatalog.expressions.labels.cheer = '𠮷'.repeat(128)
  Object.assign(maxCatalog.expressions.overrides, { east: { cheer: '😀'.repeat(128) } })
  for (let i = 0; i < 62; i++) (maxCatalog.expressions.labels as Record<string, string>)['e' + i] = '说明' + i
  assert.equal(Object.keys(checkPortraitCatalog(maxCatalog).expressions.labels).length, 64)
})

test('独立预览复核作品的表情及本页锚点，原全身 PNG 无需分镜', () => {
  installPortraits(checkPortraitCatalog(portraitFixture()))
  const actor = {id:'east', x:50, focus:true, src:'./assets/east.png'}
  const scene = {id:'a',turn:1,player:'',speaker:null,silent:false,text:'你好。',motion:'cut',background:null}
  const read = (page: unknown) => readStory({title:'测试',pages:[page]},'https://localhost/').pages[0]
  assert.equal(read({...scene,actors:[actor]}).actors[0].expression,null)
  const shot = (expression: unknown) => ({...scene,camera:'normal',cue:'hold', action:null,actors:[{...actor,expression}]})
  const cue = {initial:'still',initial_eye:null,after:[{phrase:'你好',target:'cheer',eye:'circle_eyes'},{phrase:'。',target:'still',eye:null}]}
  assert.deepEqual(read(shot(cue)).actors[0].expression,cue)
  assert.throws(()=>read({...shot(cue),text:'你好！'}),TypeError)
  assert.throws(()=>read({...shot(cue),text:'。你好'}),TypeError)
  assert.throws(()=>read(shot({...cue,after:cue.after[0]})),TypeError)
  assert.throws(()=>read(shot({...cue,initial_eye:'unknown'})),TypeError)
  const emoji = (phrase:string) => ({...shot({...cue,after:[{phrase,target:'cheer',eye:null}]}),text:'☀️🌤'})
  assert.equal(read(emoji('🌤')).actors[0].expression?.after[0].phrase,'🌤')
  assert.throws(()=>read(emoji('🌤'[0])),TypeError)
  assert.throws(()=>read(shot(undefined)),TypeError)
  assert.throws(()=>read(shot({...cue,initial:'unknown'})),TypeError)
  assert.throws(()=>read({...shot(cue),text:'你好，你好。'}),TypeError)
  assert.throws(()=>read({...shot(cue),silent:true}),TypeError)
  assert.throws(()=>read({...shot(cue),origin:'body',text:'### 你好'}),TypeError)
  assert.equal(read({...shot(cue),motion:'step',action:'lift'}).action,'lift')
  assert.throws(()=>read({...shot(cue),motion:'cut',action:'lift'}),TypeError)
  assert.throws(()=>read({...scene,actors:[actor],action:null}),TypeError)
  assert.throws(()=>read({...scene,actors:[actor],action:'lift',motion:'step'}),TypeError)
  assert.throws(()=>read({...scene,camera:'normal',cue:'hold',actors:[{...actor,expression:cue}]}),TypeError)
})

test('正式应用仅交付入口、按需阅读器和合并样式，依赖许可随脚本一起嵌入', async () => {
  await assert.rejects(buildWeb('preview/index.tsx'), /Unknown browser entry/)
  const files = await buildWeb(false)
  assert.deepEqual([...files.keys()].sort(), ['adv/replay.js', 'app.js', 'ui.css'])
  assert.match(files.get('ui.css')!, /\{[^}]+\}/)
  const notices = files.get('app.js')!.split('*/', 1)[0]
  for (const name of ['@solidjs/web', 'solid-js', '@kobalte/core']) {
    assert.ok(notices.includes(name), name)
  }
  assert.match(notices, /Copyright/)
})

test('从指定页切换、同页正文不变、跨轮继承，分叉从各自的上一个背景继续', () => {
  const catalog = ['a','b','c']
  const original = ['提到远方','走进室内','还在里面','回到门外']
  const t = bindBackgrounds(catalog, 'a', original, [
    {page:2, background:'b', transition:'door'}, {page:4, background:'a', transition:'travel'}
  ])
  assert.deepEqual(t.frames.map(f=>f.background), ['a','b','b','a'])
  assert.deepEqual(t.frames.map(f=>f.transition), [null,'door',null,'travel'])
  assert.deepEqual(t.frames.map(f=>f.data), original)
  assert.deepEqual(t.required, ['a','b'])
  assert.equal(bindBackgrounds(catalog, t.end, ['续'], []).end,'a')
  assert.equal(bindBackgrounds(catalog, t.frames[2].background, ['分叉'], []).end,'b')
  assert.deepEqual(bindBackgrounds(catalog,'a',['走入'],[{page:1,background:'b',transition:'door'}]).required,['b'])
  const overnight = bindBackgrounds(catalog, 'a', ['隔天','继续'], [{page:1,background:'a',transition:'skip'}])
  assert.deepEqual(overnight.frames.map(f=>[f.background,f.transition]), [['a','skip'],['a',null]])
})

test('拒绝未知背景、无效或重复切换和倒序', () => {
  const apply = (changes: BackgroundChange[]) => bindBackgrounds(['a','b','c'],'a',['x','y'],changes)
  const cut = (page:number, background:string): BackgroundChange => ({page,background,transition:'cut'})
  for (const page of [0,-1,1.5,3]) assert.throws(()=>apply([cut(page,'b')]), /页码/)
  for (const page of [1,2]) assert.throws(()=>apply([cut(2,'b'),cut(page,'c')]), /页码/)
  for (const background of ['a','d']) assert.throws(()=>apply([cut(2,background)]), /目标背景/)
  assert.throws(()=>apply([{...cut(2,'b'),transition:'fade'} as unknown as BackgroundChange]), /转场/)
  assert.throws(()=>bindBackgrounds(['b'],'c',['x'],[]),/起始/)
})

test('手写演示保留旧的动作字段，新增转场不依赖人物分镜，跳时可留在同一背景', () => {
  const old = {id:'first',turn:1,player:'',speaker:null,silent:false,text:'天色将晚。',motion:'fade',background:'a.png',actors:[]}
  const read = (next:unknown) =>
    readStory({title:'预览',pages:[old,next]}, 'https://localhost/').pages
  const next = {...old,id:'next',background:'b.png',motion:'cut'}
  assert.equal(read(next)[0].motion,'fade')
  for (const transition of ['gradual','light','cut','door','travel','skip']) {
    const [first,second] = read({...next,transition})
    assert.equal(first.transition,undefined)
    assert.equal(second.transition,transition)
    assert.equal(second.motion,'cut')
  }
  assert.equal(read({...next,transition:'skip',background:'./a.png'})[1].transition,'skip')
  assert.throws(()=>read({...next,transition:'light',background:'./a.png'}), /transition/)
  assert.throws(()=>read({...next,transition:'fade'}), /transition/)
})

test('巡览按相邻机位底图和地点换景，差分互切时沿用同一机位', () => {
  const background = (id:string, place:string, reference:string|null = null) =>
    ({id, place, reference, title:id, condition:'日间', caption:'空镜'})
  const backgrounds = [
    background('dawn','shop','seats'), background('night','shop','seats'),
    background('seats','shop'), background('counter','shop'), background('stove','kitchen')
  ]
  const {pages} = tour({scenes:{demo:'dawn'},backgrounds},'demo')
  assert.deepEqual(pages.map(p=>p.transition), [null,'gradual','gradual','cut','travel'])
  assert(pages.every(p=>p.motion === 'cut'))
})

test('背景清单、预览与历史地址使用相同的内置编号边界', async () => {
  installPortraits(checkPortraitCatalog(portraitFixture()))
  const samples = new URL('../tests/fixtures/adv-background-ids.json', import.meta.url)
  const cases: [string, boolean][] = JSON.parse(await readFile(samples, 'utf8'))
  for (const [id, accepted] of cases) {
    const entry = {id, title:'测试', place:'room', caption:'空镜', condition:'日间', reference:null}
    const preview = () => tour({scenes:{demo:id}, backgrounds:[entry]}, 'demo')
    const openingBackground = '/adv/' + id + '.png'
    const history = () => historyPage({before:0, opening:'开场', openingTime:'09:00', openingBackground, turns:[], assets:{backgrounds:[],portraits:false}}, 0)
    if (accepted) {
      assert.equal(preview().pages[0].background, './assets/' + id + '.png')
      assert.equal(history().openingBackground, openingBackground)
    } else {
      assert.throws(preview, /背景条目无效/, id)
      assert.throws(history, TypeError, id)
    }
  }
})

test('背景包拒绝未绑定场景、重复条目和跨地点差分', () => {
  const normal={id:'test',title:'测试',place:'room',caption:'空镜',condition:'日间',reference:null}
  const data={scenes:{demo:'test'},backgrounds:[normal]}
  assert.throws(()=>tour(data,'__proto__'),/没有该场景/)
  assert.throws(()=>tour({...data,backgrounds:[normal,normal]},'demo'),/重复/)
  assert.throws(()=>tour({...data,backgrounds:[normal,{...normal,id:'next',place:'road',reference:'test'}]},'demo'),/同一地点/)
  assert.equal(tour({...data,backgrounds:[{...normal,view:'面向窗边'}]},'demo').pages.length,1)
  assert.throws(()=>tour({...data,backgrounds:[{...normal,place:'local-room'}]},'demo'),/背景条目无效/)
  for (const view of ['', '   ', 1 as unknown as string]) {
    assert.throws(()=>tour({...data,backgrounds:[{...normal,view}]},'demo'),/背景条目无效/)
  }
  assert.throws(()=>tour({...data,backgrounds:[normal,{...normal,id:'next',reference:'test',view:'另一机位'}]},'demo'),/背景条目无效/)
})

test('两份发行开局正确绑定早晨和清晨，浏览器仅能读取选定的故事与图片', async t => {
  const manifest = new URL('../content/nekopara/assets/backgrounds/manifest.json',import.meta.url)
  const bundle: { backgrounds: unknown[]; art_direction: Record<string, string> } = JSON.parse(await readFile(manifest,'utf8'))
  const guides = Object.values(bundle.art_direction)
  for (const file of guides) assert.ok((await readFile(new URL(file,manifest),'utf8')).trim())
  for (const [scene,first] of [['la-soleil-friday','living-morning'],['la-soleil-sunday','living-dawn']]) {
    const {server,url}=await preview({scene})
    t.after(()=>server.close())
    const content=await (await fetch(url+'content.json')).json()
    assert(!Object.hasOwn(content.portraits,'expressionTracks'))
    checkPortraitCatalog(content.portraits)
    const data=await (await fetch(url+'story.json')).json()
    assert.equal(data.pages.length,bundle.backgrounds.length)
    assert.equal(data.pages[0].background,'./assets/'+first+'.png')
    const index = await fetch(url)
    assert.equal(index.status,200)
    assert.match(await index.text(),/href="\.\/adv\.css"[\s\S]*href="\.\/ui\.css"/)
    assert.equal((await fetch(url+'favicon.ico')).status,204)
    assert.equal((await fetch(url+'favicon.ico',{method:'POST'})).status,404)
    assert.equal((await fetch(url+'favicon.ico?foo')).status,404)
    const styles = await fetch(url+'ui.css')
    assert.equal(styles.status,200)
    assert.match(styles.headers.get('content-type')!,/text\/css/)
    assert.match(await styles.text(),/\{[^}]+\}/)
    const script = await fetch(url+'index.js')
    assert.equal(script.status,200)
    assert.match(script.headers.get('content-type')!,/javascript/)
    assert.match((await script.text()).split('*/',1)[0], /@solidjs\/web/)
    for(const p of data.pages){
      const res=await fetch(new URL(p.background,url))
      assert.equal(res.headers.get('content-type'),'image/png')
      const b=Buffer.from(await res.arrayBuffer())
      assert.ok(Math.abs(b.readUInt32BE(16)/b.readUInt32BE(20)-16/9)<.02)
    }
    for(const f of ['runtime.toml','assets/manifest.json',...guides.map(file=>'assets/'+file),'assets/unknown.png','api/state','app.js','view.tsx','story.ts',
      'dialog.css','licenses.md','ui.css.map','preview/index.tsx']){
      assert.equal((await fetch(url+f)).status,404)
    }
  }
})
