import {test} from 'node:test'
import assert from 'node:assert/strict'
import {mkdtemp, mkdir, readFile, writeFile, rm} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {fileURLToPath} from 'node:url'
import {spawnSync} from 'node:child_process'
import {prepareTurn, selectionCatalog} from './selection.ts'

test('按物理空间共享说明，不把图注、完整美术设定或其他空间的说明交给判景', () => {
  const bundle = {spaces:{room:'室内，门外是街道'},art_direction:{places:'不应发送'},
    backgrounds:['day','night'].map(id=>({id,title:'室内',place:'room',condition:id,caption:'不应发送'}))}
  assert.deepEqual(selectionCatalog(bundle), {
    day:{place:'室内',time:'day',space:'室内，门外是街道'},
    night:{place:'室内',time:'night',space:'室内，门外是街道'}
  })
  assert.throws(()=>selectionCatalog({...bundle,spaces:{room:' '}}), /缺少背景空间说明 day/)
  assert.throws(()=>selectionCatalog({...bundle,spaces:{...bundle.spaces,other:'未绑定'}}), /多余条目/)
})

test('存档正文与 Web 共用分页，主控身份与发言人分别保留，不接受两种分页来源', () => {
  const row={turn:7,input:'晓：我去结账。',body:'[晓走进店内。]\n\n秋：*坐在外面*我等你。',background:'private'}
  const {request,frames}=prepareTurn(row,{},'outside','晓')
  assert.equal(request.viewpoint,'晓')
  assert.deepEqual(request.pages,[
    {page:1,speaker:'晓',body:'我去结账。'},
    {page:2,speaker:null,body:'[晓走进店内。]'},
    {page:3,speaker:'秋',body:'*坐在外面*我等你。'}
  ])
  assert.deepEqual(frames.map(p=>p.id),['7-input-0','7-0','7-1'])
  assert.ok(frames.every(p=>p.background===null && !p.player))
  assert.throws(()=>prepareTurn({...row,pages:['重复']},{},'outside','晓'), /无效回合/)
  assert.throws(()=>prepareTurn(row,{},'outside'), /无效主控名/)
  assert.throws(()=>prepareTurn(row,{},'outside',' '), /无效主控名/)
})

test('离线回放按页继承，缺图、输入漂移和非法背景均不发布剧本', async t => {
  const root = await mkdtemp(join(tmpdir(), 'nekos-adv-'))
  t.after(() => rm(root, {recursive:true,force:true}))
  const records = join(root,'records')
  await mkdir(records)
  const save = (name: string, value: unknown) => writeFile(join(root,name+'.json'), JSON.stringify(value))
  const source = {
    title:'试验', scene:'arrival', bundle:'manifest.json',
    turns:[
      {turn:1,input:'出门',pages:['起身','走出家门']},
      {turn:2,input:'等车',pages:['坐在车站']}
    ]
  }
  const catalog = {room:{place:'房间',time:'早晨'},road:{place:'街边',time:'早晨'}}
  await save('manifest',{scenes:{arrival:'room'},backgrounds:[
    {id:'room',title:'房间',condition:'早晨'}, {id:'road',title:'街边',condition:'早晨'}
  ]})
  await save('source',source)
  for(const row of source.turns){
    const start=row.turn===1?'room':'road'
    const pages=row.pages.map((body,i)=>({page:i+1,body}))
    await save('records/'+row.turn+'.input',{catalog,start,player:row.input,pages})
    await save('records/'+row.turn+'.output',{value:{changes:row.turn===1?[{page:2,background:'road'}]:[]}})
  }
  const replay = (output: string)=>spawnSync(process.execPath, [
    fileURLToPath(new URL('replay.ts',import.meta.url)),
    '--input',join(root,'source.json'),'--output',join(root,output),'--results',records
  ],{encoding:'utf8'})
  const result = async (run: string,name: string)=>JSON.parse(await readFile(join(root,run,name+'.json'),'utf8'))
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=', 'base64')
  await save('source',{...source, title:' '})
  assert.match(replay('bad-title').stderr,/title/)
  await save('source',source)
  await writeFile(join(root,'room.png'),png)
  assert.match(replay('missing').stderr,/缺少背景/)
  assert.deepEqual(await result('missing','missing'),['road'])
  assert.deepEqual(await result('missing','requests'),[{id:'road',place:'街边',time:'早晨',firstPage:'1-2'}])
  await assert.rejects(result('missing','story'),{code:'ENOENT'})
  await writeFile(join(root,'road.png'),'test street')
  assert.match(replay('bad-png').stderr,/无效的 PNG/)
  await assert.rejects(result('bad-png','story'),{code:'ENOENT'})
  await writeFile(join(root,'road.png'),png)
  const run=replay('nested/ready')
  assert.equal(run.status,0,run.stderr)
  const {pages}: {pages:{background:string; motion:string}[]}=await result('nested/ready','story')
  assert.deepEqual(pages.map(p=>p.background),['./assets/room.png','./assets/road.png','./assets/road.png'])
  assert.deepEqual(pages.map(p=>p.motion),['cut','fade','cut'])
  assert.deepEqual(await result('nested/ready','requests'),[])
  await save('records/1.output',{value:{changes:[]}})
  assert.match(replay('stale').stderr,/起始画面与记录不一致/)
  await save('records/1.output',{value:{changes:[{page:1,background:'elsewhere'}]}})
  assert.match(replay('bad').stderr,/未知或重复/)
})
