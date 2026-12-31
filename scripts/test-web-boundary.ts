import { installPortraits } from '../web/adv/portraits.ts'
import manifestFixture from '../tests/fixtures/config/assets/characters/v1-internal/manifest.json' with {type:'json'}
import { readPortraitManifest } from './adv-portraits.ts'
import test from 'node:test'
import assert from 'node:assert/strict'
import { commandResult, historyPage, snapshot } from '../web/protocol/boundary.ts'
import { commands, quote } from '../web/protocol/commands.ts'
import { readExpression } from '../web/adv/direction.ts'
import { bodyLine, inputLine, reactionText } from '../web/adv/line.ts'
import { replayPages } from '../web/adv/pages.ts'
import { readStory } from '../web/adv/story.ts'

installPortraits(readPortraitManifest(manifestFixture).portraits)

test('全量预载只接受内置背景清单，拒绝重复和私图地址', () => {
  const page = {before: 0, opening: null, openingTime: null, openingBackground: null, turns: []}
  assert.throws(() => historyPage(page, 0), TypeError)
  const read = (backgrounds: unknown) => historyPage({...page, assets:{backgrounds,portraits:true}}, 0).assets.backgrounds
  assert.deepEqual(read(['/adv/shop.png']), ['/adv/shop.png'])
  for (const invalid of [null, ['/adv/a.png','/adv/a.png'], ['/adv/../a.png'],[null],
    ['/api/adv/0193210b-abcd-7001-8000-000000000003']]) assert.throws(() => read(invalid), TypeError)
})

test('立绘按实际分页落位，保留画外署名，禁止越界、错位和无效焦点', () => {
  const both = [{id:'chocola',x:30,focus:false,expression:null},{id:'vanilla',x:70,focus:true,expression:null}]
  const cut = {camera:'normal',cue:'cut', action:null,staging:null,actors:both}
  const history = (direction: unknown) => historyPage({before:5,opening:null,openingTime:null,openingBackground:null,assets:{backgrounds:[],portraits:false},turns:[
    {turn:6,time:'10:10',input:'早',body:'[厨房里\n有声音。]\n红豆：*隔门*好啦！',backgrounds:null,transitions:null,direction}
  ]},6)
  const frames = [cut,cut,{...cut,action:'lift'}]
  const legacy = replayPages(history([cut,cut,{...cut,action:'look'}]))[2]
  assert.equal(legacy.action,null)
  assert.equal(legacy.motion,'cut')
  const {pages} = readStory({title:'测试',pages:replayPages(history(frames))},'https://localhost/')
  assert.equal(pages.length,3)
  assert.equal(pages[2].speaker,'红豆')
  assert.equal(pages[2].motion,'step')
  assert.equal(pages[2].actors[1].src,'https://localhost/api/adv/actors/v1/vanilla.png')
  const {staging: _, ...missingStaging} = cut
  void _
  for(const invalid of [frames.slice(0,2),{},[cut,cut,null],[cut,cut,missingStaging],[cut,cut,{...cut,staging:undefined}],
     ...[{camera:'near'},{cue:'guess'},{cue:'lift'},{action:'guess'},{action:undefined},
      {action:'lift',actors:both.map(a=>({...a,focus:true}))},{actors:both.slice().reverse()},{actors:[both[0]]},
      {actors:[{...both[1],id:'../secret'}]},{actors:[{...both[1],id:'absent'}]},
      {actors:[{...both[1],x:101}]},{actors:[both[1],both[1]]}].map(change=>[cut,cut,{...cut,...change}])]){
    assert.throws(()=>history(invalid),TypeError)
  }
})

test('多人合影经过历史及预览边界，保留八人顺序，切回双人仍能读旧站位', () => {
  const cast = ['shigure','azuki','maple','chocola','vanilla','coconut','cinnamon','fraise']
    .map((id, i) => ({ id, x: 8 + 12*i, focus: true, expression: null }))
  const group = (n: number) => ({camera:'group',cue:'cut', action:null,staging:null,actors:cast.slice(0,n)})
  const oldPair = {camera:'normal',cue:'cut', action:null,staging:null,actors:[{...cast[3],x:30},{...cast[4],x:70}]}
  const shots = [group(5),group(6),group(7),group(8),oldPair]
  const history = (direction: unknown) => historyPage({before:0,opening:null,openingTime:null,openingBackground:null,assets:{backgrounds:[],portraits:false},turns:[
    {turn:1,time:'10:00',input:'',body:'[集合。]\n[又来了一人。]\n[站好。]\n[合影。]\n[两人看照片。]',backgrounds:null,transitions:null,direction}
  ]},1)
  const {pages} = readStory({title:'合影',pages:replayPages(history(shots))},'https://localhost/')
  assert.deepEqual(pages.map(p => p.actors.length), [5,6,7,8,2])
  assert.deepEqual(pages[3].actors.map(a => a.id),cast.map(a => a.id))
  assert.deepEqual(pages[4].actors.map(a => a.x),[30,70])
  for (const invalid of [
    {...group(8),camera:'normal'}, {...group(8),camera:'near'}, group(2),
    {...group(8),actors:[...cast,{...cast[0],x:99}]}
  ]) assert.throws(() => history([...shots.slice(0,3),invalid,oldPair]),TypeError)
})

test('窗口首轮自带表情，短语只匹配本页实际文字，拒绝署名、动作、歧义和陌生目标', () => {
  const frame = (expression: unknown) => ({
    camera:'normal', cue:'hold', action:null, staging:null, actors:[{id:'chocola',x:50,focus:true,expression}]
  })
  const cue = (phrase:string, target = 'surprise', eye: string | null = null) =>
    ({initial:'neutral', initial_eye:null, after:[{phrase,target,eye}]})
  const phrases = ['早安', '开门', '给香草的', '到了。', '好呀', '再会']
  const frames = phrases.map(phrase => frame(cue(phrase)))
  const history = (direction: unknown) => historyPage({
    before:12, opening:null, openingTime:null, openingBackground:null, assets:{backgrounds:[],portraits:true},
    turns:[{turn:13,time:'10:00',input:'店长: 早安！\n[开门]',backgrounds:null,transitions:null,direction,
      body:'巧克力：*放下给香草的盒子*饼干是给香草的！\n[门铃响了。\n她到了。]\n好好好呀\n再会。'}]
  },13)
  const pages = readStory({title:'窗口首轮',pages:replayPages(history(frames))},'https://localhost/').pages
  assert.deepEqual(pages.map(p=>p.actors[0].expression),phrases.map(phrase=>cue(phrase)))
  const reject = (index:number, value:unknown) => assert.throws(
    () => history(frames.with(index, frame(value))), TypeError)
  reject(0, cue('店长'))
  reject(1, cue('[开门]'))
  reject(2, cue('巧克力'))
  reject(2, cue('放下'))
  reject(2, cue('到了。'))
  reject(3, cue('到了。]'))
  reject(4, cue('好好'))
  for (const value of [null, undefined, {}, {initial:'neutral'}, {initial:'neutral',after:[]},
    {initial:'constructor',initial_eye:null,after:[]}, {initial:'neutral',initial_eye:'unknown',after:[]},
    cue(''), cue('再会 '), cue('再会','__proto__'), cue('再会','neutral'), cue('再会','surprise','unknown'),
    {...cue('再会'),track:'hidden'},
    {initial:'neutral', initial_eye:null, after:[{phrase:'再会',target:'smile',eye:null,offset:1}]}]) reject(5, value)
  // Eye-only change on the same base target is valid for an actor that owns the eye,
  // and rejected for an actor that does not own it.
  assert(history(frames.with(5, frame(cue('再会', 'neutral', 'circle_eyes')))).turns.length === 1)
  assert.throws(() => history(frames.with(5, {
    camera:'normal', cue:'hold', action:null, staging:null,
    actors:[{id:'vanilla',x:50,focus:true,expression:cue('再会','neutral','star_eyes')}]
  })), TypeError)
})

test('历史窗口与故事页逐人复核两段表情，允许共用短语和回到页首目标', () => {
  const first = {phrase:'早安', target:'surprise', eye:null}
  const second = {phrase:'早安呀', target:'neutral', eye:null}
  const history = (after:unknown) => historyPage({
    before:12, opening:null, openingTime:null, openingBackground:null, assets:{backgrounds:[],portraits:true},
    turns:[{turn:13,time:'10:00',input:'',body:'巧克力：*说早安*早安呀！',backgrounds:null,transitions:null,direction:[
      {camera:'normal',cue:'hold', action:null,staging:null,actors:[
        {id:'chocola',x:30,focus:true,expression:{initial:'neutral',initial_eye:null,after}},
        {id:'vanilla',x:70,focus:true,expression:{initial:'smile',initial_eye:null,after:[first]}}
      ]}
    ]}]
  },13)
  for (const after of [[], [first], [first,second]]) {
    const pages = replayPages(history(after))
    const [page] = readStory({title:'新回合',pages},'https://localhost/').pages
    assert.deepEqual(page.actors.map(a=>a.expression),[
      {initial:'neutral',initial_eye:null,after}, {initial:'smile',initial_eye:null,after:[first]}
    ])
  }
  for (const invalid of [
    null, first, [null], [first,null], [first,second,{phrase:'！',target:'smile',eye:null}],
    [first,{...second,target:'surprise'}], [first,{...second,target:'unknown'}],
    [first,{...second,eye:'unknown'}],
    [first,{...second,phrase:'早安'}], [first,{...second,phrase:'安'}],
    [first,{...second,phrase:'早'}], [first,{...second,phrase:'说早安'}],
    [first,{...second,offset:3}]
  ]) assert.throws(()=>history(invalid),TypeError)
})

const empty = {version: 'first', last: {notice: null}, active: null, session: null,
  receipt: null, retry: null, roster: [], readyBackgrounds: [], pendingBackgrounds: []}

test('私图就绪通知只接受配对存档内的不重复私图地址与显式预测标记', () => {
  const row = {src:'/api/adv/0193210b-abcd-7001-8000-000000000001', predicted:true}
  const session = {id:'book',scene:null,player:'店长',count:1,time:'09:00',options:null}
  const read = (readyBackgrounds: unknown) => snapshot({...empty,session,readyBackgrounds})
  assert.deepEqual(read([row]).readyBackgrounds, [row])
  for (const bad of [null, [row,row], [{...row,predicted:'yes'}], [{...row,src:'/adv/shop-day.png'}],
    [{...row,src:'https://elsewhere.invalid'+row.src}], [{...row,src:row.src+'?ignored'}]]) {
    assert.throws(() => read(bad), TypeError)
  }
  assert.throws(() => snapshot({...empty,readyBackgrounds:[row]}), TypeError)
  assert.deepEqual(snapshot({...empty,session,pendingBackgrounds:[row.src]}).pendingBackgrounds,[row.src])
  for (const pendingBackgrounds of [undefined,null,[null],[row.src,row.src],['/adv/shop.png'],[row.src+'?query']]) {
    assert.throws(()=>snapshot({...empty,session,pendingBackgrounds}),TypeError)
  }
  assert.throws(()=>snapshot({...empty,pendingBackgrounds:[row.src]}),TypeError)
  assert.throws(()=>snapshot({...empty,session,pendingBackgrounds:[row.src],readyBackgrounds:[row]}),TypeError)
})

test('快照接受未选档和空选项，拒绝异常的取消权限与回合数', () => {
  assert.equal(snapshot(empty).session, null)
  const session = {id: 'book', scene: null, player: '店长', count: 1, time: '09:00', options: null}
  const active = {id: 'job', phase: '处理中', seconds: 2, cancel: false, cancelling: false}
  assert.deepEqual(snapshot({...empty, session, active}).session?.options, [])
  assert.throws(() => snapshot({...empty, active: {...active, cancel: 'false'}}), TypeError)
  assert.throws(() => snapshot({...empty, active: {...active, cancel: true, cancelling: true}}), TypeError)
  assert.throws(() => snapshot({...empty, session: {...session, count: -1}}), TypeError)
  assert.throws(() => commandResult({accepted: true}), TypeError)
})

test('受理和回执必须匹配原请求，区分在途与终态，拒绝未知的重试对象', () => {
  const receipt = {id:'before',status:'completed'}
  const retry = {kind:'options',input:'看看茶具',origin:'initial'}
  const next = {...empty, receipt, retry, last:{id:'after',status:'failed'},roster:['店长']}
  assert.deepEqual(snapshot(next, 'before').receipt, receipt)
  assert.deepEqual(snapshot(next, 'before').retry, retry)
  const success={...receipt,retryOf:'first'}
  assert.deepEqual(snapshot({...next,receipt:success},'before').receipt,success)
  assert.throws(()=>snapshot({...next,receipt:{...success,retryOf:'before'}},'before'),TypeError)
  assert.throws(()=>snapshot({...next,receipt:{...success,status:'failed'}},'before'),TypeError)
  assert.throws(()=>snapshot({...next,retry:{...retry,origin:''}},'before'),TypeError)
  assert.throws(()=>snapshot({...next,retry:{...retry,origin:45}},'before'),TypeError)
  assert.throws(()=>snapshot(next,'after'),TypeError)
  assert.throws(()=>snapshot({...next, last:{id:'before',status:'failed'}},'before'),TypeError)
  assert.throws(()=>snapshot({...next,receipt:{...receipt,status:'active'}},'before'),TypeError)
  assert.throws(()=>snapshot({...next,receipt:{...receipt,status:'ok'}},'before'),TypeError)
  assert.throws(()=>snapshot({...next,retry:{...retry,kind:'draft'}},'before'),TypeError)
  assert.throws(()=>snapshot({...next,roster:[true]},'before'),TypeError)
  assert.throws(()=>commandResult({accepted:'after'},'before'),TypeError)
  assert.equal(commandResult({duplicate:true},'before').accepted,'before')
})

test('只有新受理的正文操作可以带回玩家台词', () => {
  const ack = {accepted:'task',options:false,playerInput:'嘉祥：早安。'}
  assert.equal(commandResult(ack,'task').playerInput,ack.playerInput)
  assert.equal(commandResult({accepted:'task',options:true,playerInput:null}).playerInput,null)
  for(const value of [
    {...ack,options:true}, {...ack,playerInput:42}, {...ack,playerInput:'  '},
    {duplicate:true,playerInput:'旧稿'}, {confirmTurn:true,playerInput:'旧稿'},
    {prefill:'编辑',playerInput:'旧稿'}, {...ack,notice:'错误'}
  ]) assert.throws(()=>commandResult(value,'task'),TypeError)
})

test('回看确认与受理互斥，帮助按分组解码并保留原内容', () => {
  const confirm = commandResult({confirmTurn:true}, 'task')
  assert.equal(confirm.confirmTurn,true)
  assert.equal(confirm.accepted,null)
  assert.equal(confirm.help,null)
  const group = {title:'故事', entries:[{command:':continue',description:'旁观一轮。'}]}
  const result = commandResult({help:[group]})
  assert.deepEqual(result.help,[group])
  assert.equal(result.confirmTurn,false)
  assert.equal(commandResult({accepted:'task'}, 'task').confirmTurn,false)
  for (const data of [
    {confirmTurn:'true'}, {confirmTurn:false}, {confirmTurn:null}, {confirmTurn:true,accepted:'task'},
    {confirmTurn:true,duplicate:true}, {confirmTurn:true,help:[group]}, {confirmTurn:true,text:'ok'},
    {help:[group],accepted:'task'}, {help:[group],prefill:'旧稿'}, {help:[]}, {help:'文字'},
    {help:[{...group,title:' '}]}, {help:[{...group,entries:[]}]},
    {help:[{...group,entries:[{command:1,description:'说明'}]}]},
    {help:[{...group,entries:[{command:':help'}]}]}
  ]) assert.throws(()=>commandResult(data,'task'),TypeError)
})

test('存档和场景读取分叉信息与简介，拒绝错误字段类型', () => {
  const save = {id:'book',scene:'开场',player:'店长',count:2,time:'09:00',parent:'base',forkTurn:0}
  const scene = {id:'opening',title:'开场',summary:'第一天'}
  assert.deepEqual(commandResult({saves:[save]}).saves,[save])
  assert.deepEqual(commandResult({scenes:[scene]}).scenes,[scene])
  assert.throws(()=>commandResult({saves:[{...save,forkTurn:-1}]}),TypeError)
  assert.throws(()=>commandResult({saves:[{...save,parent:null}]}),TypeError)
  assert.throws(()=>commandResult({saves:[{...save,forkTurn:3}]}),TypeError)
  assert.throws(()=>commandResult({scenes:[{...scene,summary:false}]}),TypeError)
})

test('历史窗口仅接受连续且止于请求位置的回合', () => {
  const row = (turn: number) => ({turn, time: '09:00', input: '问候', body: '早安。', backgrounds: null, transitions: null})
  const data = {before: 1, turns: [row(2), row(3)], opening: null, openingTime: null, openingBackground: null, assets:{backgrounds:[],portraits:false}}
  assert.deepEqual(historyPage(data, 3), data)
  assert.throws(() => historyPage(data, 4), TypeError)
  assert.throws(() => historyPage({...data, turns: [row(2),row(2)]}, 3), TypeError)
  assert.throws(() => historyPage({...data, turns: []}, 1), TypeError)
  assert.throws(() => historyPage({...data, openingTime:'09:00'}, 3), TypeError)
  assert.throws(() => historyPage({...data, opening:'开场', openingTime:'09:00'}, 3), TypeError)
  assert.deepEqual(historyPage({...data, before: 0, turns: []}, 0).turns, [])
})

test('判景和 Web 对空行、换行、跨段旁白与未闭合方括号使用同一页序', async () => {
  const {readFile} = await import('node:fs/promises')
  const {paragraphs} = await import('../web/adv/paragraphs.ts')
  const cases = JSON.parse(await readFile(new URL('../tests/fixtures/adv-pages.json',import.meta.url),'utf8'))
  for (const [raw, pages] of cases) assert.deepEqual(paragraphs(raw), pages)
})

test('立绘表情与 Web 读者对署名和短语锚点使用同一跨语言边界样本', async () => {
  const {readFile} = await import('node:fs/promises')
  type Case = {origin: 'input' | 'body', line: string, speaker: string | null, anchor: string, accept: string[], reject: string[]}
  const cases: Case[] = JSON.parse(await readFile(new URL('../tests/fixtures/adv-expression-anchors.json',import.meta.url),'utf8'))
  assert(cases.some(c => c.origin === 'input') && cases.some(c => c.origin === 'body'))
  for (const sample of cases) {
    const parsed = sample.origin === 'input' ? inputLine(sample.line) : bodyLine(sample.line)
    assert.equal(parsed.speaker, sample.speaker, sample.line)
    assert.equal(reactionText(parsed), sample.anchor, sample.line)
    const cue = (phrase: string) => ({initial: 'neutral', initial_eye: null, after: [{phrase, target: 'smile', eye: null}]})
    const shot = (phrase: string) => ({
      camera: 'normal', cue:'hold', action:null, staging:null, actors: [{id: 'vanilla', x: 50, focus: true, expression: cue(phrase)}]
    })
    const runHistory = (phrase: string) => historyPage({
      before: 0, opening: null, openingTime: null, openingBackground: null,
      assets: {backgrounds: [], portraits: true},
      turns: [{
        turn: 1, time: '10:00',
        input: sample.origin === 'input' ? sample.line : '',
        body: sample.origin === 'body' ? sample.line : '续。',
        backgrounds: null, transitions: null,
        direction: sample.origin === 'input'
          ? [shot(phrase), {camera: 'empty', cue:'cut', action:null, staging:null, actors: []}]
          : [shot(phrase)]
      }]
    }, 1)
    for (const phrase of sample.accept) {
      assert.deepEqual(
        readExpression(cue(phrase), parsed, 'vanilla'),
        cue(phrase),
        `${sample.line} -> ${phrase}`
      )
      assert(runHistory(phrase).turns.length === 1, `${sample.line} -> ${phrase}`)
    }
    for (const phrase of sample.reject) {
      assert.throws(
        () => readExpression(cue(phrase), parsed, 'vanilla'),
        TypeError,
        `${sample.line} !-> ${phrase}`
      )
      assert.throws(() => runHistory(phrase), TypeError, `${sample.line} !-> ${phrase}`)
    }
  }
})

test('跨历史窗口逐页取图，未知地点清空背景，拒绝路径越界和错位', async () => {
  const {replayPages} = await import('../web/adv/pages.ts')
  const row = {turn:17,time:'09:00',input:'甲：走吧。',body:'[出门。\n\n到达。]\n乙：*回头*走吧。'}
  const history = (backgrounds: unknown) => historyPage({before:16,opening:null,openingTime:null,openingBackground:null,assets:{backgrounds:[],portraits:false},turns:[{...row, backgrounds, transitions:[null,null,null]}]},17)
  const frames = ['/adv/shop-day.png', null, '/adv/street-day.png']
  assert.deepEqual(replayPages(history(frames)).map(p => p.background), frames)
  for (const bad of [frames.slice(1), [], 'x', [null,null,'/adv/../secret.png'],
    ['https://example.com/adv/a.png',null,null], [null,3,null]]) assert.throws(() => history(bad), TypeError)
})

test('转场按玩家输入和正文逐页生效，窗口补载、同图跳时和空镜不依赖分镜', () => {
  const room = '/adv/room.png', night = '/adv/room-night.png', desk = '/adv/desk.png'
  const kitchen = '/api/adv/01941dbc-9c75-7032-929f-e15f2fa42121'
  const first = {turn:1, time:'10:00', input:'[窗外暗了。]', body:'[开灯。]\n[望向书桌。]',
    backgrounds:[night, room, desk], transitions:['gradual', 'light', 'cut'], direction:null}
  const second = {turn:2, time:'11:00', input:'[穿过门。]', body:'[回房。]\n[次日。]\n[天亮了。]',
    backgrounds:[kitchen, room, room, room], transitions:['door', 'travel', 'skip', null], direction:null}
  const assets = {backgrounds:[room, night, desk], portraits:false}
  const full = historyPage({before:0, opening:'开场', openingTime:'09:00', openingBackground:room,
    assets, turns:[first, second]}, 2)
  const window = historyPage({before:1, opening:null, openingTime:null, openingBackground:null,
    assets, turns:[second]}, 2)
  const pages = replayPages(full)
  assert.deepEqual(pages.slice(-4), replayPages(window))
  assert.deepEqual(pages.map(p => p.transition), [null, ...first.transitions, ...second.transitions])
  assert(pages.every(p => p.actors.length === 0 && p.motion === 'cut'))
  const story = readStory({title:'空镜', pages}, 'https://localhost/')
  assert.deepEqual(story.pages.map(p => p.transition), pages.map(p => p.transition))
  const batch = replayPages(window)
  assert.equal(readStory({title:'新窗口', pages:batch}, 'https://localhost/').pages[0].transition, 'door')
  // Loading an earlier window restores the missing source and rechecks adjacency.
  const gap = {...pages[3], background:null, transition:null}
  assert.throws(() => readStory({title:'断镜', pages:[gap,...batch]}, 'https://localhost/'), /transition/)
})

test('拒绝历史中缺失、错位、未知、目标不匹配或跨缺页的转场', () => {
  const a = '/adv/room.png', b = '/adv/desk.png'
  const data = {before:0, opening:'开场', openingTime:'09:00', openingBackground:a,
    assets:{backgrounds:[a, b], portraits:false}}
  const row = {turn:1, time:'09:30', input:'[抬头。]', body:'[看见书桌。]', backgrounds:[a, b]}
  const read = (transitions: unknown, backgrounds: unknown = row.backgrounds) =>
    historyPage({...data, turns:[{...row, backgrounds, transitions}]}, 1)
  assert.doesNotThrow(() => read([null,'cut']))
  assert.doesNotThrow(() => read(['skip','skip']))
  assert.throws(() => historyPage({...data, turns:[row]}, 1), TypeError)
  for (const invalid of [null, 'cut', [], [null], [null,'cut',null], [null,3], [null,{}],
    [null,'fade'], [null,null], ['cut','cut'], ['gradual','skip'], ['door','travel']]) {
    assert.throws(() => read(invalid), TypeError)
  }
  assert.throws(() => read([null,null], null), TypeError)
  assert.throws(() => read([null,'skip'], [a,null]), TypeError)
  assert.throws(() => read([null,'light'], [null,b]), TypeError)
  const gap = {...row, backgrounds:null, transitions:null}
  const next = {...row, turn:2, transitions:['skip','cut']}
  assert.throws(() => historyPage({...data, turns:[gap,next]}, 2), TypeError)
  const privateUrl = '/api/adv/01941dbc-9c75-7032-929f-e15f2fa42121'
  const privateEnd = {...row, backgrounds:[a,privateUrl], transitions:[null,'gradual']}
  const fixed = {...next, transitions:[null,'cut']}
  assert.doesNotThrow(() => historyPage({...data, turns:[privateEnd,fixed]}, 2))
  const another = {...fixed, backgrounds:['/api/adv/01941dbc-9c75-7032-929f-e15f2fa42122',b]}
  assert.throws(() => historyPage({...data, turns:[privateEnd,another]}, 2), TypeError)
  assert.throws(() => historyPage({...data, turns:[{...row, transitions:[null,'cut']},fixed]}, 2), TypeError)
})

test('仅允许按服务器分配的图片身份读取私图，不接受目录、查询串或私有开场图', () => {
  const url = '/api/adv/01941dbc-9c75-7032-929f-e15f2fa42121'
  const page = {before:0,opening:'开场',openingTime:'08:00',openingBackground:null,assets:{backgrounds:[],portraits:false},
    turns:[{turn:1,time:'09:00',input:'',body:'抵达。',backgrounds:[url],transitions:[null]}]}
  assert.deepEqual(historyPage(page,1),page)
  assert.throws(()=>historyPage({...page,openingTime:null},1),TypeError)
  assert.throws(()=>historyPage({...page,openingTime:42},1),TypeError)
  assert.throws(()=>historyPage({...page,openingBackground:url},1),TypeError)
  for(const invalid of [url+'?x=1',url+'/../../state',url.toUpperCase(),'/api/adv/local-place','/api/adv/']) {
    assert.throws(()=>historyPage({...page,turns:[{...page.turns[0],backgrounds:[invalid]}]},1),TypeError)
  }
})

test('走位证据可以引用开头星号动作，首次载入只恢复已有距离，拒绝断开的相邻镜头', () => {
  const start={playerNear:null,nearPlayer:[],facing:null,pan:0,leaning:[]}
  const state={...start,nearPlayer:['vanilla']}
  const actor={id:'vanilla',x:50,focus:true,expression:null}
  const move={p:1,op:'toward',who:'vanilla',to:'玩家',side:'auto',evidence:'挪近半步'}
  const frame={actors:[actor],cue:'hold',camera:'normal',action:null}
  const first={...frame,staging:{start,state,lens:1,before:['vanilla'],moves:[move]}}
  const last={...frame,staging:{start:state,state,lens:1,before:['vanilla'],moves:[]}}
  const read=(direction:unknown)=>historyPage({before:5,opening:null,openingTime:null,openingBackground:null,
    assets:{backgrounds:[],portraits:true},turns:[{turn:6,time:'10:10',input:'',
      body:'香草：*挪近半步*一起看吧。\n[两人望向窗外。]',backgrounds:null,transitions:null,direction}]},6)
  const pages=replayPages(read([first,last]))
  assert.deepEqual(pages[1].staging?.state,state)
  assert.equal(pages[0].motion,'step')
  for(const bad of [{...move,p:2},{...move,evidence:'窗外'},{...move,who:'玩家'},
    {...move,op:'back'},{...move,side:'right'}]){
    assert.throws(()=>read([{...first,staging:{...first.staging,moves:[bad]}},last]))
  }
  assert.throws(()=>read([first,{...last,staging:{...last.staging,start,state:start}}]))
  assert.throws(()=>read([first,{...last,staging:{...last.staging,before:['maple']}}]))
})

test('历史边界校验 enter_toward、带朝向的 leaning 以及空镜清空走位末态', () => {
  const emptyPose={playerNear:null,nearPlayer:[],facing:null,pan:0,leaning:[]}
  const nearPose={...emptyPose,nearPlayer:['vanilla']}
  const leanPose={...nearPose,leaning:[{id:'vanilla',dir:-1 as const}]}
  const actor={id:'vanilla',x:69,focus:true,expression:null}
  const f1={
    actors:[actor],cue:'enter',camera:'normal',action:null,
    staging:{
      before:[],start:emptyPose,state:nearPose,lens:1,
      moves:[{p:1,op:'enter_toward',who:'vanilla',to:'玩家',side:'right',evidence:'小跑进来'}]
    }
  }
  const f2={
    actors:[actor],cue:'hold',camera:'normal',action:null,
    staging:{
      before:['vanilla'],start:nearPose,state:leanPose,lens:1,
      moves:[{p:2,op:'lean_hold',who:'vanilla',to:'玩家',side:'auto',evidence:'凑近细看'}]
    }
  }
  const f3={
    actors:[],cue:'cut',camera:'empty',action:null,
    staging:{before:['vanilla'],start:leanPose,state:emptyPose,lens:0,moves:[]}
  }
  const read=(direction:unknown)=>historyPage({before:0,opening:null,openingTime:null,openingBackground:null,
    assets:{backgrounds:[],portraits:true},turns:[{turn:1,time:'10:10',input:'',
      body:'香草：*小跑进来*早安。\n香草：*凑近细看*嗯？\n[转到窗外空镜。]',backgrounds:null,transitions:null,direction}]},1)
  const pages=replayPages(read([f1,f2,f3]))
  assert.deepEqual(pages[0].staging?.state,nearPose)
  assert.deepEqual(pages[1].staging?.state,leanPose)
  assert.deepEqual(pages[2].staging?.state,emptyPose)
  // Reject wrong lean dir, string leaning, missing staging key, and non-empty state on empty frame
  assert.throws(()=>read([f1,{...f2,staging:{...f2.staging,state:{...nearPose,leaning:[{id:'vanilla',dir:1}]}}},f3]),TypeError)
  assert.throws(()=>read([f1,{...f2,staging:{...f2.staging,state:{...nearPose,leaning:['vanilla']}}},f3]),TypeError)
  assert.throws(()=>read([f1,f2,{...f3,staging:{...f3.staging,state:leanPose}}]),TypeError)
  assert.throws(()=>read([{actors:[actor],cue:'enter',camera:'normal',action:null},f2,f3]),TypeError)
})

test('命令构造器正确转义单引号并生成协议约定的命令串', () => {
  assert.equal(quote("it's ok"), "'it'\\''s ok'")
  assert.equal(commands.continueTurn(), ':continue')
  assert.equal(commands.retry(), ':retry')
  assert.equal(commands.advRetry(3), ':adv-retry 3')
  assert.equal(commands.options(), ':options')
  assert.equal(commands.options('   '), ':options')
  assert.equal(commands.options("go to 'shop'"), ":options -- 'go to '\\''shop'\\'''")
  assert.equal(commands.choose(2), ':choose 2')
  assert.equal(commands.choose(2, true), ':choose --edit 2')
  assert.equal(commands.list('session'), ':session list')
  assert.equal(commands.list('scene'), ':scene list')
  assert.equal(commands.loadSession('s-1'), ":session load -- 's-1'")
  assert.equal(commands.newSession(), ':session new')
  assert.equal(commands.newSession('la-soleil'), ":session new -- 'la-soleil'")
  assert.equal(commands.fork(0), ":fork '#0'")
  assert.equal(commands.fork(4), ":fork '#4'")
  assert.equal(commands.switchPlayer("水无月'嘉祥"), ":player -- '水无月'\\''嘉祥'")
  assert.equal(commands.debug('attempt --input'), ':debug attempt --input')
  assert.equal(commands.help(), ':help')
})
