import test from 'node:test'
import assert from 'node:assert/strict'
import { createClient } from '../src/cli/repl/web/frontend/client.ts'

// No browser, timers, storage, or network. Explicitly drive refreshes, including
// the SSE invalidation which can arrive before the command reply.
function fixture(t) {
  const saved = globalThis.EventSource
  const streams = []
  globalThis.EventSource = class {
    static OPEN = 1
    static CLOSED = 2
    constructor(){ this.readyState = 1; streams.push(this) }
    close(){ this.readyState = 2 }
  }
  t.after(() => {
    if (saved === undefined) delete globalThis.EventSource
    else globalThis.EventSource = saved
  })
  const state = {
    version:'v1', active:null, retry:null, roster:[], last:{},
    session:{id:'A',scene:null,player:'店长',count:0,time:'09:00',options:null}
  }
  const changes = [], commands = [], checks = []
  const api = {
    state, streams, checks, commands, changes, resets:0,
    client:createClient((data, change)=>changes.push(change),()=>api.resets++),
    command:({id})=>Response.json({accepted:id}),
    cancel:()=>Response.json({}),
    status:()=>null,
    history:()=>Response.json({before:0,opening:'序幕',openingBackground:null,turns:[]})
  }
  t.mock.method(globalThis,'fetch',async (url,init)=>{
    if(url==='/api/state') {
      const id = init.headers['X-Request']
      checks.push(id)
      const status = api.status(id)
      if(status instanceof Response) return status
      return Response.json({...state,receipt:status ? {id,status}:null})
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
  await c.perform(()=>c.execute(c.draft(),false,true))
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
  await c.perform(()=>c.execute(':continue'))
  assert.equal(c.confirming(),true)
  assert.equal(c.busy(),true)
  await c.perform(()=>c.execute(':continue'))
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
      f.state.retry={kind:'turn',input:'原稿'}
      f.status=()=>'cancelled'
      return Response.json({accepted:id})
    }
    await c.execute(c.draft(),false,true)
    await c.sync()
    assert.equal(c.draft(),'原稿')
    if(edited)c.setDraft('新稿')
    f.command=({id})=>{
      f.state.version=id
      f.state.last={id,status:'completed'}
      f.state.retry=null
      f.status=()=>'completed'
      return Response.json({accepted:id})
    }
    await c.execute(':retry')
    await c.sync()
    assert.equal(c.draft(),edited?'新稿':'')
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
  assert.equal(c.session().id,'A')
  assert.equal(c.draft(),'甲')
  f.history=history
  await c.reconnect()
  assert.equal(c.session().id,'B')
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

test('事件流接通后补读版本，明确拒绝超长请求时不进入待确认状态',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  f.state.version='v2'
  f.streams[0].onopen()
  await new Promise(resolve=>setImmediate(resolve))
  assert.equal(c.state().version,'v2')
  c.setDraft('长稿')
  f.command=()=>new Response(null,{status:413})
  await c.perform(()=>c.execute(c.draft(),false,true))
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
  await c.perform(()=>c.execute(c.draft(),false,true))
  assert.equal(c.notice(),'已完成')
  assert.equal(c.noticeKind(),'success')
  assert.equal(c.draft(),'')
  assert.equal(f.commands.length,1)
})

test('查询列表失败不提示重新提交，取消中不能重复发送，确认后继续等待主机终态',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  f.command=()=>{throw Error('offline')}
  await c.perform(()=>c.list('session'))
  assert.equal(c.confirming(),false)
  assert.equal(f.checks.at(-1),undefined)
  assert.match(c.notice(),/连接中断/)
  f.state.active={id:'active',phase:'等待',seconds:1,cancel:true,cancelling:false}
  await c.sync()
  let calls=0
  f.cancel=({id})=>{
    assert.equal(id,'active')
    calls++
    f.state.active={...f.state.active,cancel:false,cancelling:true}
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

test('建议方向仅由匹配的成功回执清除，不误清正文或生成期间的新编辑',async t=>{
  const f=fixture(t), c=f.client
  await c.sync()
  c.setDraft('未发台词')
  for(const changed of [false,true]){
    c.setHint('去书店')
    await c.execute(':options 去书店',false,false,{hint:c.hint()})
    const {id}=f.commands.at(-1)
    assert.equal('hint' in f.commands.at(-1),false)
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
    const {id}=f.commands.at(-1)
    f.state.version=id
    f.state.last={id,status}
    f.state.retry={kind:'options',input:'先吃饭'}
    f.status=()=>status
    await c.sync()
    assert.equal(c.hint(),'先吃饭')
    if(status==='failed'){
      c.setHint('先喝茶')
      c.setHint('先吃饭')
    }
    await c.execute(':retry')
    const retryId=f.commands.at(-1).id
    f.state.version=retryId
    f.state.last={id:retryId,status:'completed'}
    f.state.retry=null
    f.status=()=>'completed'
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
