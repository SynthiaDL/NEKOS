import assert from 'node:assert/strict'
import { test } from 'node:test'
import { readFile } from 'node:fs/promises'
import { bindBackgrounds } from './adv-backgrounds.mjs'
import { preview, tour } from './adv-preview.mjs'
import { checkPortraitCatalog } from './adv-portraits.mjs'
import { portraitPack } from '../src/cli/repl/web/frontend/adv/portraits.ts'

function portraitFixture() {
  const lens = { anchorY:40, crop:450, maxHeightCqw:120, headroom:'standard', glanceCqw:1.1 }
  return {
    canvas: { width:640, height:900 },
    motion: { enterCqw:3, exitCqw:4, liftCqh:1.2 },
    pair: { chinY:300, clearancePx:80 },
    headroom: { standard: { minPx:48, heightPct:3, addPx:18 } },
    lenses: { single:{...lens}, together:{...lens,anchorY:100}, near:{...lens,crop:375} },
    layouts: [{ positions:[50], lens:'single' }, { positions:[27,71], lens:'together' }],
    actors: [
      { id:'east', name:'东', aliases:['东边'], groupLayer:3, pairFrame:{anchorY:55,crop:410} },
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
  assert.deepEqual(pair,pack.shot('normal',catalog.actors.toReversed()))
  assert.deepEqual([pair.anchorY,pair.crop,pair.maxHeightCqw,pair.glance],[55,410,105,1.1])
  assert.equal(pack.shot('normal',[catalog.actors[0]]).anchorY,40)
  assert.equal(pack.shot('near',[catalog.actors[0]]).crop,375)
  assert.equal(pack.shot(undefined,[{id:'guest'}]),undefined)
})

test('清单拒绝越界取景、重复身份、错配的站位和未经声明的样式', () => {
  for (const [change,reason] of [
    [p=>p.canvas.height=0,/canvas/],
    [p=>p.canvas.width=500000,/canvas/],
    [p=>p.actors[0].id='west',/actors.west/],
    [p=>p.actors[1].aliases=['东边'],/west.name/],
    [p=>p.actors[1].pairFrame.anchorY=119,/west.pairFrame/],
    [p=>p.actors[1].pairMaxHeightCqw=125,/west.pairMaxHeightCqw/],
    [p=>p.actors[1].pairLeftPositions=[48,38],/west.pairLeftPositions/],
    [p=>p.actors[1].style='opacity:0',/additional properties/],
    [p=>p.layouts[1].positions=[30],/positions/],
    [p=>p.layouts[1].lens='absent',/lens/],
    [p=>p.lenses.near.crop=890,/near/],
    [p=>p.lenses.single.headroom='hidden',/headroom/],
    [p=>p.pair.chinY=100,/chinY/],
    [p=>delete p.motion.liftCqh,/liftCqh/]
  ]) {
    const data = portraitFixture()
    change(data)
    assert.throws(()=>checkPortraitCatalog(data), reason)
  }
})

test('从指定页切换、同页正文不变、跨轮继承，分叉从各自的上一个背景继续', () => {
  const catalog = ['a','b','c']
  const original = ['提到远方','走进室内','还在里面','回到门外']
  const t = bindBackgrounds(catalog, 'a', original, [
    {page:2, background:'b'}, {page:4, background:'a'}
  ])
  assert.deepEqual(t.frames.map(f=>f.background), ['a','b','b','a'])
  assert.deepEqual(t.frames.map(f=>f.data), original)
  assert.deepEqual(t.required, ['a','b'])
  assert.equal(bindBackgrounds(catalog, t.end, ['续'], []).end,'a')
  assert.equal(bindBackgrounds(catalog, t.frames[2].background, ['分叉'], []).end,'b')
  assert.deepEqual(bindBackgrounds(catalog,'a',['走入'],[{page:1,background:'b'}]).required,['b'])
})

test('拒绝未知背景、无效或重复切换和倒序', () => {
  const apply = changes => bindBackgrounds(['a','b','c'],'a',['x','y'],changes)
  for (const page of [0,-1,1.5,3]) assert.throws(()=>apply([{page,background:'b'}]), /页码/)
  for (const page of [1,2]) assert.throws(()=>apply([{page:2,background:'b'},{page,background:'c'}]), /页码/)
  for (const background of ['a','d']) assert.throws(()=>apply([{page:2,background}]), /目标背景/)
  assert.throws(()=>bindBackgrounds(['b'],'c',['x'],[]),/起始/)
})

test('背景包拒绝未绑定场景、重复条目和跨地点差分', () => {
  const normal={id:'test',title:'测试',place:'room',caption:'空镜',condition:'日间',reference:null}
  const data={scenes:{demo:'test'},backgrounds:[normal]}
  assert.throws(()=>tour(data,'__proto__'),/没有该场景/)
  assert.throws(()=>tour({...data,backgrounds:[normal,normal]},'demo'),/重复/)
  assert.throws(()=>tour({...data,backgrounds:[normal,{...normal,id:'next',place:'road',reference:'test'}]},'demo'),/同一地点/)
})

test('两份发行开局正确绑定早晨和清晨，浏览器仅能读取选定的故事与图片', async t => {
  const manifest = new URL('../assets/la-soleil/manifest.json',import.meta.url)
  const bundle = JSON.parse(await readFile(manifest))
  const guides = Object.values(bundle.art_direction)
  for (const file of guides) assert.ok((await readFile(new URL(file,manifest),'utf8')).trim())
  for (const [scene,first] of [['la-soleil-friday','living-morning'],['la-soleil-sunday','living-dawn']]) {
    const {server,url}=await preview({scene})
    t.after(()=>server.close())
    const data=await (await fetch(url+'story.json')).json()
    assert.equal(data.pages.length,bundle.backgrounds.length)
    assert.equal(data.pages[0].background,'./assets/'+first+'.png')
    assert.equal((await fetch(url)).status,200)
    assert.equal((await fetch(url+'favicon.ico')).status,204)
    assert.equal((await fetch(url+'favicon.ico',{method:'POST'})).status,404)
    assert.equal((await fetch(url+'favicon.ico?foo')).status,404)
    const dialog = await fetch(url+'dialog.css')
    assert.equal(dialog.status,200)
    assert.match(dialog.headers.get('content-type'),/text\/css/)
    const script = await fetch(url+'index.js')
    assert.equal(script.status,200)
    assert.match(script.headers.get('content-type'),/javascript/)
    for(const p of data.pages){
      const res=await fetch(new URL(p.background,url))
      assert.equal(res.headers.get('content-type'),'image/png')
      const b=Buffer.from(await res.arrayBuffer())
      assert.ok(Math.abs(b.readUInt32BE(16)/b.readUInt32BE(20)-16/9)<.02)
    }
    for(const f of ['runtime.toml','assets/manifest.json',...guides.map(file=>'assets/'+file),'assets/unknown.png','api/state','app.js','view.tsx','story.ts']){
      assert.equal((await fetch(url+f)).status,404)
    }
  }
})
