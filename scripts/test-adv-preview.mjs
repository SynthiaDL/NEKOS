import assert from 'node:assert/strict'
import { test } from 'node:test'
import { readFile } from 'node:fs/promises'
import { bindBackgrounds } from './adv-backgrounds.mjs'
import { preview, tour } from './adv-preview.mjs'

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
