import { installPortraits } from '../web/adv/portraits.ts'
import manifestFixture from '../tests/fixtures/config/assets/characters/v1-internal/manifest.json' with {type:'json'}
import { readPortraitManifest } from './adv-portraits.ts'
import test, {type TestContext} from 'node:test'
import assert from 'node:assert/strict'
import { createEffect, createRoot, flush } from 'solid-js'
import { isServer } from '@solidjs/web'
import { createClient, type Change } from '../web/client.ts'
import { createDraftEditor, createSyncSlot } from '../web/drafts.ts'

installPortraits(readPortraitManifest(manifestFixture).portraits)

// Explicitly drive refreshes, including an SSE invalidation before the
// command reply. Only the lifecycle test provides browser event targets.
type Client = ReturnType<typeof createClient>
type Command = { id: string; input: string; version: string; reviewTurn?: number }
type Active = { id: string; phase: string; seconds: number; cancel: boolean; cancelling: boolean }
type Reply = Response | Promise<Response>
type MockAPI = {
  client: Client; resets: number
  command(body: Command): Reply
  cancel(body: {id:string}): Reply
  status(id: string | undefined): string | {status:'completed', retryOf:string} | null | Response
  history(headers: Record<string,string>): Reply
}

function fixture(t: TestContext, published?: (client: Client, change: Change) => void) {
  const saved = globalThis.EventSource
  const streams: Stream[] = []
  class Stream {
    readyState = 1
    onopen!: () => void
    onmessage!: () => void
    static OPEN = 1
    static CLOSED = 2
    constructor(){ streams.push(this) }
    close(){ this.readyState = 2 }
  }
  Object.defineProperty(globalThis,'EventSource',{value:Stream,configurable:true,writable:true})
  t.after(() => {
    if (saved === undefined) Reflect.deleteProperty(globalThis,'EventSource')
    else globalThis.EventSource = saved
  })
  const state = {
    version:'v1', active:null as Active | null, retry:null as {kind:string; input:string; origin:string} | null, roster:[], last:{},
    readyBackgrounds:[] as {src:string; predicted:boolean}[],
    pendingBackgrounds:[] as string[],
    session:{id:'A',scene:null,player:'店长',count:0,time:'09:00',options:null}
  }
  const changes: Change[] = [], commands: Command[] = [], checks: (string|undefined)[] = []
  const api: MockAPI & {state:typeof state; streams:Stream[]; checks:typeof checks; commands:Command[]; changes:Change[]} = {
    state, streams, checks, commands, changes, resets:0,
    client:createClient((_data, change)=>{
      changes.push(change)
      published?.(api.client, change)
    },()=>api.resets++,'fixture-host'),
    command:({id})=>Response.json({accepted:id}),
    cancel:()=>Response.json({}),
    status:()=>null,
    history:()=>Response.json({before:0,opening:'序幕',openingTime:'09:00',openingBackground:null,turns:[],assets:{backgrounds:[],portraits:false}})
  }
  t.mock.method(globalThis,'fetch',async (url: string,init: {headers:Record<string,string>; body:string})=>{
    if(url==='/api/state') {
      const id = init.headers['X-Request']
      checks.push(id)
      const status = api.status(id)
      if(status instanceof Response) return status
      const receipt = typeof status === 'string' ? {id,status} : status && {id,...status}
      return Response.json({...state,receipt},{headers:{'X-NEKOS-Host':'fixture-host'}})
    }
    if(url==='/api/history') return api.history(init.headers)
    if(url==='/api/cancel') return api.cancel(JSON.parse(init.body))
    if(url==='/api/command') {
      const body = JSON.parse(init.body)
      commands.push(body)
      return api.command(body)
    }
    throw Error('unexpected fixture request '+url)
  })
  return api
}

test('受理预览按请求和版本隔离，取消或失败移除预览并保留草稿',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('草稿')
  for(const status of ['failed','cancelled']){
    f.command=({id})=>Response.json({accepted:id,options:false,playerInput:'[递杯子]'})
    const {accepted:id}=await c.execute(':choose 1')
    assert(id)
    assert.deepEqual(c.pendingReply(),{id,text:'[递杯子]'})
    f.state.active={id,phase:'执行中',seconds:1,cancel:true,cancelling:false}
    f.status=()=>'active'
    await c.sync()
    assert.deepEqual(c.pendingReply(),{id,text:'[递杯子]'})
    f.state.active=null
    f.state.version=id
    f.state.last={id,status}
    f.status=()=>status
    await c.sync()
    assert.equal(c.pendingReply(),undefined)
    assert.equal(c.draft(),'草稿')
  }
  assert.deepEqual(f.changes,['reset'])
})

test('先到的历史只跟随本页提交的玩家输入，迟到的受理回包不复活预览',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  const row=(turn:number)=>({turn,input:'早安',body:'你好',time:'09:01',backgrounds:null,transitions:null})
  f.history=()=>Response.json({before:0,opening:null,openingTime:null,openingBackground:null,assets:{backgrounds:[],portraits:false},
    turns:Array.from({length:f.state.session.count},(_,i)=>row(i+1))})
  f.command=async ({id})=>{
    f.state.session.count=1
    f.state.version='v2'
    f.state.last={id,status:'completed'}
    await c.sync()
    return Response.json({accepted:id,playerInput:'早安'})
  }
  await c.execute('早安')
  assert.equal(c.pendingReply(),undefined)
  f.state.session.count=2
  f.state.version='v3'
  f.state.last={id:'other-tab',status:'completed'}
  f.status=()=>'completed'
  await c.sync()
  assert.deepEqual(f.changes,['reset','reply','append'])
})

test('同一调用栈内编辑后立即发送并连点只受理一次，后来重写的同文草稿保留', async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  const accepted=Promise.withResolvers<Response>()
  f.command=()=>accepted.promise
  c.setDraft('早安。')
  const send=()=>c.perform(async()=>{await c.execute(c.draft(),false,true)})
  const first=send(), second=send()
  assert.equal(c.locked(),true)
  assert.equal(f.commands.length,1)
  const {id,input}=f.commands[0]
  assert.equal(input,'早安。')
  accepted.resolve(Response.json({accepted:id}))
  await Promise.all([first,second])
  assert.equal(c.confirming(),true)
  c.setDraft('换一句。')
  c.setDraft('早安。')
  f.state.version='v2'
  f.state.last={id,status:'completed'}
  f.status=()=>'completed'
  await c.sync()
  assert.equal(c.locked(),false)
  assert.equal(c.draft(),'早安。')
})

test('同次刷新结算旧稿并切档，阅读器同步看到新档和新游标，回切不复活已发稿',async t=>{
  const seen: unknown[][]=[]
  const f=fixture(t,(c,change)=>{
    seen.push([change,c.session()?.id,c.before(),c.draft(),c.hint()])
  }), c=f.client
  await c.sync()
  c.setDraft('应清稿')
  c.setHint('应保留')
  await c.execute(c.draft(),false,true)
  f.status=id=>id===f.commands[0].id ? 'completed' : null
  f.state.version='v2'
  f.state.session.id='B'
  f.state.session.count=2
  const row=(turn:number)=>({turn,time:'09:00',input:'',body:'早安。',backgrounds:null,transitions:null})
  const opening=f.history
  f.history=()=>Response.json({before:1,opening:null,openingTime:null,openingBackground:null,turns:[row(2)],assets:{backgrounds:[],portraits:false}})
  await c.sync()
  f.history=()=>Response.json({before:0,opening:null,openingTime:null,openingBackground:null,turns:[row(1)],assets:{backgrounds:[],portraits:false}})
  assert.deepEqual(await Promise.all([c.earlier(),c.earlier()]),[true,false])
  f.state.version='v3'
  f.state.session.id='A'
  f.state.session.count=0
  f.history=opening
  await c.sync()
  assert.deepEqual(seen,[
    ['reset','A',0,'',''],['reset','B',1,'',''],
    ['retain','B',0,'',''],['reset','A',0,'','应保留']
  ])
})

test('浏览器卸载后关闭订阅和监听，进行中的同步不能重建连接', {skip:isServer}, async t=>{
  const window=new EventTarget()
  for(const [key,value] of Object.entries({window,document:new EventTarget(),location:{hash:''}})) {
    const previous=Object.getOwnPropertyDescriptor(globalThis,key)
    Object.defineProperty(globalThis,key,{value,configurable:true})
    t.after(()=>{
      if(previous) Object.defineProperty(globalThis,key,previous)
      else Reflect.deleteProperty(globalThis,key)
    })
  }
  const drafts:string[]=[]
  let dispose: (() => void) | undefined
  const f=createRoot(stop=>{
    dispose=stop
    const api=fixture(t)
    createEffect(api.client.draft, value=>{drafts.push(value)})
    return api
  })
  t.after(()=>dispose?.())
  flush()
  assert.equal(f.checks.length,1)
  await f.client.sync()
  assert.equal(f.streams.length,1)
  f.client.setDraft('先写一句。')
  f.client.setDraft('最后一稿。')
  assert.equal(f.client.draft(),'最后一稿。')
  flush()
  assert.deepEqual(drafts,['','最后一稿。'])
  window.dispatchEvent(new Event('offline'))
  await f.client.perform(async()=>{await f.client.execute('不能离线发送')})
  assert.equal(f.commands.length,0)
  const requested=Promise.withResolvers<void>(), response=Promise.withResolvers<Response>()
  f.state.version='v2'
  f.state.session.id='B'
  f.history=()=>{requested.resolve();return response.promise}
  const refresh=f.client.sync()
  await requested.promise
  const queued=f.client.sync()
  assert(dispose)
  dispose()
  dispose=undefined
  assert.equal(f.streams[0].readyState,2)
  const requests=f.checks.length
  response.resolve(Response.json({before:0,opening:null,openingTime:null,openingBackground:null,turns:[],assets:{backgrounds:[],portraits:false}}))
  await Promise.all([refresh,queued])
  f.streams[0].onmessage()
  window.dispatchEvent(new Event('online'))
  assert.equal(f.checks.length,requests)
  assert.equal(f.streams.length,1)
  assert.deepEqual(f.changes,['reset'])
})

test('受理回复丢失且其他页面已提交下一条命令时，同一请求的已完成回执仍能清稿', async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('只发一次')
  f.command = ()=>{
    f.state.last = {id:'another-tab',status:'completed'}
    f.state.version = 'v3'
    f.status = id=>id===f.commands[0].id ? 'completed' : null
    throw Error('response dropped')
  }
  await c.perform(async()=>{await c.execute(c.draft(),false,true)})
  assert.equal(f.commands.length,1)
  assert.equal(f.checks.at(-1),f.commands[0].id)
  assert.equal(c.draft(),'')
  assert.equal(c.busy(),false)
})

test('未确认时不重发，手动再发复用原 ID，重复受理不会重写草稿',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('保留我的草稿')
  f.command = ()=>{throw Error('response dropped')}
  f.status = ()=>{throw Error('offline')}
  await c.perform(async()=>{await c.execute(':continue')})
  assert.equal(c.confirming(),true)
  assert.equal(c.busy(),true)
  await c.perform(async()=>{await c.execute(':continue')})
  assert.equal(f.commands.length,1)
  f.status = ()=>null
  await c.reconnect()
  assert.equal(c.busy(),false)
  assert.ok(c.notice().includes('尚未确认'))
  f.command = ({id})=>{
    f.state.active={id,phase:'等待',seconds:3,cancel:true,cancelling:false}
    f.status=()=>'active'
    return Response.json({duplicate:true})
  }
  await c.perform(async()=>{
    const result=await c.execute(':continue')
    assert.equal(result.accepted,f.commands[0].id)
    await c.sync()
  })
  assert.deepEqual(f.commands[0],f.commands[1])
  assert.equal(c.busy(),true)
  f.state.version='v2'
  f.state.active=null
  f.status=()=>'completed'
  await c.sync()
  assert.equal(c.draft(),'保留我的草稿')
  assert.equal(c.busy(),false)
})

test('取消后通过按钮重试只清理原封不动的关联草稿',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  for(const edited of [true,false]){
    c.setDraft('原稿')
    f.command=({id})=>{
      f.state.version=id
      f.state.last={id,status:'cancelled'}
      f.state.retry={kind:'turn',input:'原稿',origin:id}
      f.status=()=>'cancelled'
      return Response.json({accepted:id})
    }
    await c.execute(c.draft(),false,true)
    await c.sync()
    assert.equal(c.draft(),'原稿')
    const origin=f.commands.at(-1)!.id
    if(edited)c.setDraft('新稿')
    f.command=({id})=>{
      f.state.version=id
      f.state.last={id,status:'completed'}
      f.state.retry=null
      f.status=()=>({status:'completed',retryOf:origin})
      return Response.json({accepted:id})
    }
    await c.execute(':retry')
    await c.sync()
    assert.equal(c.draft(),edited?'新稿':'')
  }
})

test('无关命令失败或上次重试取消，都不能把原重试对象改绑到新草稿',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  for(const fromDraft of [true,false]) {
    c.setDraft('原稿')
    await c.execute(c.draft(),false,true)
    const origin=f.commands.at(-1)!.id
    f.state.version=origin
    f.state.retry={kind:'turn',input:'原稿',origin}
    f.state.last={id:'other-tab',status:'failed'}
    f.status=()=>'failed'
    await c.sync()

    if(fromDraft)c.setDraft(':adv-retry 0')
    await c.execute(':adv-retry 0',false,fromDraft)
    const unrelated=f.commands.at(-1)!.id
    f.state.version=unrelated
    f.state.last={id:unrelated,status:'failed'}
    await c.sync()
    await c.execute(':retry')
    const cancelled=f.commands.at(-1)!.id
    f.state.version=cancelled
    f.state.last={id:cancelled,status:'cancelled'}
    f.status=()=>'cancelled'
    await c.sync()
    assert.equal(c.draft(),fromDraft?':adv-retry 0':'原稿')

    await c.execute(':retry')
    f.state.version=f.commands.at(-1)!.id
    f.state.last={id:f.state.version,status:'completed'}
    f.state.retry=null
    f.status=()=>({status:'completed',retryOf:origin})
    await c.sync()
    assert.equal(c.draft(),fromDraft?':adv-retry 0':'')
  }
})

test('同文不同请求的重试不清旧稿，真正的重试回执可以晚于状态到达',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  for(const replaced of [true,false]){
    c.setDraft('同文')
    f.command=({id})=>Response.json({accepted:id})
    await c.execute(c.draft(),false,true)
    const origin=f.commands.at(-1)!.id
    f.state.retry={kind:'turn',input:'同文',origin}
    f.state.version=origin
    f.state.last={id:origin,status:'failed'}
    f.status=()=>'failed'
    await c.sync()
    if(replaced){
      f.state.version='other-tab'
      f.state.retry={kind:'turn',input:'同文',origin:'other-id'}
      f.state.last={id:'other-id',status:'failed'}
      await c.sync()
    }
    const retryOf=f.state.retry.origin
    f.command=async({id})=>{
      f.state.version=id
      f.state.last={id,status:'completed'}
      f.state.retry=null
      await c.sync()
      f.status=()=>({status:'completed',retryOf})
      throw Error('response dropped')
    }
    await c.perform(async()=>{await c.execute(':retry')})
    assert.equal(c.draft(),replaced?'同文':'')
  }
})

test('历史读取失败保留原档草稿，成功后按档恢复；反复未授权只撤销一次',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('甲')
  const history=f.history
  f.state.session.id='B'
  f.state.version='v2'
  f.history=()=>{throw Error('offline')}
  await c.sync()
  assert.equal(c.session()!.id,'A')
  assert.equal(c.draft(),'甲')
  f.history=history
  await c.reconnect()
  assert.equal(c.session()!.id,'B')
  assert.equal(c.draft(),'')
  assert.equal(c.hasDrafts(),true)
  c.setDraft('乙')
  f.state.session.id='A'
  f.state.version='v3'
  await c.sync()
  assert.equal(c.draft(),'甲')
  f.status=()=>Response.json({error:'配对'},{status:401})
  await c.sync()
  await c.sync()
  assert.equal(f.resets,1)
  assert.equal(c.hasDrafts(),false)
  assert.deepEqual(f.changes,['reset','reset','reset','reset'])
})

test('图片通知和重连补齐同版本就绪列表，不重发历史、打断草稿或重复提交',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('保留原稿')
  const forecast={src:'/api/adv/0193210b-abcd-7001-8000-000000000001',predicted:true}
  f.state.pendingBackgrounds=[forecast.src]
  f.streams[0].onmessage()
  await new Promise(resolve=>setImmediate(resolve))
  assert.deepEqual(c.state()!.pendingBackgrounds,[forecast.src])
  f.state.pendingBackgrounds=[]
  f.state.readyBackgrounds=[forecast]
  f.streams[0].onmessage()
  f.streams[0].onmessage()
  await new Promise(resolve=>setImmediate(resolve))
  assert.deepEqual(c.state()!.readyBackgrounds,[forecast])
  assert.deepEqual(c.state()!.pendingBackgrounds,[])
  f.state.readyBackgrounds=[{...forecast,predicted:false}]
  f.streams[0].onopen()
  await new Promise(resolve=>setImmediate(resolve))
  assert.deepEqual(c.state()!.readyBackgrounds,f.state.readyBackgrounds)
  assert.deepEqual(f.changes,['reset'])
  assert.equal(c.draft(),'保留原稿')
  assert.equal(f.commands.length,0)
})

test('事件流接通后补读版本，明确拒绝超长请求时不进入待确认状态',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  f.state.version='v2'
  f.streams[0].onopen()
  await new Promise(resolve=>setImmediate(resolve))
  assert.equal(c.state()!.version,'v2')
  c.setDraft('长稿')
  f.command=()=>new Response(null,{status:413})
  await c.perform(async()=>{await c.execute(c.draft(),false,true)})
  assert.match(c.notice(),/过长|太长/)
  assert.equal(c.noticeKind(),'error')
  assert.equal(c.confirming(),false)
  assert.equal(c.draft(),'长稿')
})

test('状态先到且受理回包丢失时仍核对原 ID，完成提示不会被确认中覆盖', async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('原稿')
  f.command=async ({id})=>{
    f.state.version='v2'
    f.state.last={id,status:'completed',notice:'已完成'}
    f.status=op=>op===id?'completed':null
    await c.sync()
    throw Error('response dropped')
  }
  await c.perform(async()=>{await c.execute(c.draft(),false,true)})
  assert.equal(c.notice(),'已完成')
  assert.equal(c.noticeKind(),'success')
  assert.equal(c.draft(),'')
  assert.equal(f.commands.length,1)
})

test('查询列表失败不提示重新提交，取消中不能重复发送，确认后继续等待主机终态',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  f.command=()=>{throw Error('offline')}
  await c.perform(async()=>{await c.list('session')})
  assert.equal(c.confirming(),false)
  assert.equal(f.checks.at(-1),undefined)
  assert.match(c.notice(),/连接中断/)
  f.state.active={id:'active',phase:'等待',seconds:1,cancel:true,cancelling:false}
  await c.sync()
  let calls=0
  f.cancel=({id})=>{
    assert.equal(id,'active')
    calls++
    f.state.active={...f.state.active!,cancel:false,cancelling:true}
    return Response.json({})
  }
  const pending=c.cancel()
  assert.equal(c.cancelling(),true)
  await Promise.all([pending,c.cancel()])
  assert.equal(calls,1)
  assert.equal(c.cancelling(),true)
  f.state.active=null
  f.state.version='v2'
  f.state.last={id:'active',status:'cancelled',notice:'已取消生成'}
  await c.sync()
  assert.equal(c.cancelling(),false)
  assert.equal(c.noticeKind(),'info')
})

test('仅统计各档非空的正文与建议方向，切档、换主控和撤销配对分别处理',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('  \t')
  c.setHint('　\n')
  assert.equal(c.hasDrafts(),false)
  c.setHint('先去书店')
  f.state.session.id='B'
  f.state.version='v2'
  await c.sync()
  assert.equal(c.hint(),'')
  assert.equal(c.hasDrafts(),true)
  c.setHint('先去公园')
  f.state.session.id='A'
  f.state.version='v3'
  await c.sync()
  assert.equal(c.hint(),'先去书店')
  c.setDraft('我的问题')
  f.state.session.player='客人'
  f.state.version='v4'
  await c.sync()
  assert.equal(c.hint(),'')
  assert.equal(c.draft(),'我的问题')
  f.status=()=>Response.json({error:'配对'},{status:401})
  await c.sync()
  assert.equal(c.hasDrafts(),false)
})

test('断线期间其他页签切档并改主控，重连只恢复原档正文和同一主控的方向',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('A 的正文')
  c.setHint('店长的方向')
  f.state.session.id='B'
  f.state.session.player='客人'
  f.state.version='v2'
  await c.sync()
  c.setHint('B 的方向')
  f.status=()=>{throw Error('offline')}
  await c.sync()
  assert(!c.online())
  f.state.session.id='A'
  f.state.version='v4'
  f.status=()=>null
  await c.reconnect()
  assert.equal(c.hint(),'')
  assert.equal(c.draft(),'A 的正文')
  f.state.session.id='B'
  f.state.version='v5'
  await c.sync()
  assert.equal(c.hint(),'B 的方向')
  f.state.session.id='A'
  f.state.session.player='店长'
  f.state.version='v6'
  await c.sync()
  assert.equal(c.hint(),'')
})

test('建议方向仅由匹配的成功回执清除，不误清正文或生成期间的新编辑',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('未发台词')
  for(const changed of [false,true]){
    c.setHint('去书店')
    await c.execute(':options 去书店',false,false,{hint:c.hint()})
    const {id}=f.commands.at(-1)!
    assert.equal('hint' in f.commands.at(-1)!,false)
    f.state.active={id,phase:'等待',seconds:1,cancel:true,cancelling:false}
    f.status=()=>'active'
    await c.sync()
    assert.equal(c.hint(),'去书店')
    if(changed)c.setHint('和朋友一起去')
    f.state.version=id
    f.state.active=null
    f.state.last={id,status:'completed'}
    f.status=()=>'completed'
    await c.sync()
    assert.equal(c.hint(),changed?'和朋友一起去':'')
    assert.equal(c.draft(),'未发台词')
    assert.equal(c.hasDrafts(),true)
  }
})

test('切档先于建议受理回包时，旧回执清除原档方向并保留新档同文草稿',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setHint('下雨了')
  f.command=async ({id})=>{
    f.state.version='v3'
    f.state.session.id='B'
    f.state.last={id:'other',status:'completed'}
    f.status=op=>op===id?'completed':null
    await c.sync()
    c.setHint('下雨了')
    return Response.json({accepted:id,options:true})
  }
  await c.execute(':options 下雨了',false,false,{hint:c.hint()})
  await c.sync()
  assert.equal(c.hint(),'下雨了')
  c.setHint('')
  f.state.version='v4'
  f.state.session.id='A'
  await c.sync()
  assert.equal(c.hint(),'')
  assert.equal(c.hasDrafts(),false)
})

test('建议失败或取消后可重试，确认时只清除未编辑的原方向',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  for(const status of ['cancelled','failed']){
    c.setHint('先吃饭')
    await c.execute(':options 先吃饭',false,false,{hint:c.hint()})
    const {id}=f.commands.at(-1)!
    f.state.version=id
    f.state.last={id,status}
    f.state.retry={kind:'options',input:'先吃饭',origin:id}
    f.status=()=>status
    await c.sync()
    assert.equal(c.hint(),'先吃饭')
    if(status==='failed'){
      c.setHint('先喝茶')
      c.setHint('先吃饭')
    }
    await c.execute(':retry')
    const retryId=f.commands.at(-1)!.id
    f.state.version=retryId
    f.state.last={id:retryId,status:'completed'}
    f.state.retry=null
    f.status=()=>({status:'completed',retryOf:id})
    await c.sync()
    assert.equal(c.hint(),status==='failed'?'先吃饭':'')
    assert.equal(c.hasDrafts(),status==='failed')
  }
})

test('回看开场时提交附带零回合，要求确认不会消费草稿或受理请求',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('等一下')
  c.setHint('先吃饭')
  f.command=()=>Response.json({confirmTurn:true})
  const result=await c.execute(c.draft(),false,true,{reviewTurn:0})
  assert.equal(result.confirmTurn,true)
  assert.equal(result.accepted,null)
  assert.equal(c.confirming(),false)
  assert.equal(c.busy(),false)
  assert.equal(c.draft(),'等一下')
  assert.equal(c.hint(),'先吃饭')
  assert.equal(f.commands[0].reviewTurn,0)
  f.command=({id})=>Response.json({accepted:id})
  await c.execute(c.draft(),false,true)
  const confirmed=f.commands[1]
  assert.equal('reviewTurn' in confirmed,false)
  assert.equal(confirmed.version,f.commands[0].version)
  assert.equal(confirmed.input,f.commands[0].input)
  f.state.version='v2'
  f.state.last={id:confirmed.id,status:'completed'}
  f.status=()=>'completed'
  await c.sync()
  assert.equal(c.draft(),'')
  assert.equal(c.hint(),'先吃饭')
})

test('同步槽立即更新并仅在值变化时通知，草稿编辑器区分编辑身份与存档/角色作用域', () => {
  const seen: number[] = []
  let dispose: (() => void) | undefined
  const [read, write] = createRoot(stop => {
    dispose = stop
    const slot = createSyncSlot(1)
    createEffect(slot[0], value => { seen.push(value) })
    return slot
  })
  try {
    flush()
    assert.deepEqual(seen, [1])
    write(1)
    write(2)
    assert.equal(read(), 2)
    write(3)
    assert.equal(read(), 3)
    flush()
    assert.deepEqual(seen, [1, 3])
  } finally {
    dispose?.()
  }

  const sessionDraft = createDraftEditor('session')
  const playerHint = createDraftEditor('player')
  const a1 = { id: 'A', player: '店长' }
  const a2 = { id: 'A', player: '客人' }
  const b1 = { id: 'B', player: '店长' }

  sessionDraft.write('早安')
  const captured = sessionDraft.capture('早安')
  assert(captured)
  assert.equal(sessionDraft.capture('晚安'), undefined)
  sessionDraft.write('修改')
  sessionDraft.write('早安')
  assert.notEqual(sessionDraft.capture('早安'), captured)
  sessionDraft.complete(captured, 'A')
  assert.equal(sessionDraft.read(), '早安')

  const kept = sessionDraft.capture('早安')
  sessionDraft.switchTo(a1, b1)
  assert.equal(sessionDraft.read(), '')
  assert.equal(sessionDraft.dirty(), true)
  sessionDraft.complete(kept, 'A')
  assert.equal(sessionDraft.dirty(), false)

  playerHint.write('去书店')
  playerHint.switchTo(a1, b1)
  assert.equal(playerHint.read(), '')
  playerHint.switchTo(b1, a2)
  assert.equal(playerHint.read(), '')
  assert.equal(playerHint.dirty(), false)
})
