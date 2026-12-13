// Run with Node 22+, Chrome, NEKOS_TEST_TLS and a compiled Rust test binary.
import {spawn} from 'node:child_process';
import {mkdtemp,rm,readFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {once} from 'node:events';
import {connect} from 'node:tls';
import {setTimeout as wait} from 'node:timers/promises';
import assert from 'node:assert/strict';

const profile=await mkdtemp(join(tmpdir(),'nekos-mobile-'));
const fixture=spawn(process.argv[2],['mobile_browser_fixture','--ignored','--nocapture']);
let browser;
async function line(child,pattern){
 let log='';
 for await(const chunk of child.stderr.iterator({destroyOnReturn:false})){
  log+=chunk;
  const found=log.match(pattern);
  if(found){child.stderr.resume();return found[0]}
 }
 throw Error(log);
}
try{
 const url=await line(fixture,/https:\/\/127\.0\.0\.1:18443\/#\w{64}/);
 const tls=connect({host:'127.0.0.1',port:18443,ca:await readFile(join(process.env.NEKOS_TEST_TLS,'root.crt'))});
 await once(tls,'secureConnect');
 assert.equal(tls.getProtocol(),'TLSv1.3');
 assert.equal(tls.getCipher().standardName,'TLS_AES_256_GCM_SHA384');
 tls.end();
 browser=spawn(process.env.CHROME||'chrome',['--headless','--no-first-run','--disable-background-networking','--ignore-certificate-errors','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank']);
 const endpoint=await line(browser,/ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/[\w-]+/);
 const tabs=await (await fetch('http://'+new URL(endpoint).host+'/json/list')).json();
 const ws=new WebSocket(tabs.find(t=>t.type==='page').webSocketDebuggerUrl);
 await once(ws,'open');
 let id=0;
 const calls=new Map();
 ws.onmessage=({data})=>{
  const msg=JSON.parse(data);
  if(calls.has(msg.id)){calls.get(msg.id)(msg);calls.delete(msg.id)}
 };
 async function call(method,params={}){
  const reply=new Promise(resolve=>calls.set(++id,resolve));
  ws.send(JSON.stringify({method,params,id}));
  const msg=await reply;
  if(msg.error)throw Error(msg.error.message);
  return msg.result;
 }
 async function js(expression){
  const r=await call('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});
  if(r.exceptionDetails)throw Error(r.exceptionDetails.exception.description);
  return r.result.value;
 }
 async function until(expr){
  for(let i=0;i<150;i++){
   if(await js(expr))return;
   await wait(80);
  }
  throw Error(expr+' '+await js('document.body.innerText'));
 }
 await call('Emulation.setDeviceMetricsOverride',{width:390,height:844,mobile:true,deviceScaleFactor:2});
 await call('Page.navigate',{url});
 await until('document.querySelector("#pages button")');
 assert.equal(await js('location.hash+document.cookie'),'');
 assert.equal(await js("fetch('/api/state',{credentials:'omit'}).then(r=>r.status)"),401);
 assert.equal(await js("api('pair',{token:"+JSON.stringify(url.split('#')[1])+"}).catch(()=>true)"),true);
 await js("draft.value='先写一段';$('send').click()");
 await until("state.last.status==='failed'&&!draft.disabled");
 assert.equal(await js('draft.value'),'先写一段');
 await js("document.querySelector('#pages button').click()");
 await until("document.querySelector('#scenes button:not(:disabled)')");
 await js("document.querySelector('#scenes button').click()");
 await until("state.session?.count===0&&!pending&&!state.active");
 await js("$('draft').value='早安';$('send').click()");
 await until("state.session.count===1&&pages.textContent.includes('欢迎回来')");
 await until("!draft.disabled&&draft.value===''");
 await js("draft.value=':options';$('send').click()");
 await until("state.active?.cancel&&state.active.phase!=='处理中'");
 assert.equal(await js("execute(':continue').catch(e=>'busy')"),'busy');
 assert.equal(await js("draft.disabled&&draft.value===':options'"),true);
 await js("$('cancel').click()");
 await until("state.last.status==='cancelled'&&!draft.disabled");
 assert.equal(await js("draft.value"),':options');
 await js("openPage('ideas');$('suggest').click()");
 await until("state.active?.cancel&&state.active.phase!=='处理中'");
 await call('Page.reload');
 await until("typeof state!=='undefined'&&state?.active?.cancel&&draft.disabled");
 await js("$('cancel').click()");
 await until("state.last.status==='cancelled'&&!state.active&&state.session.count===1");
 await js("run(':retry')");
 await until("state.session.options?.length===1&&!state.active");
 await js("openPage('ideas')");
 await until("document.querySelector('#options button:not(:disabled)')");
 await js("document.querySelector('#options button').click()");
 await until('state.session.count===2&&!state.active');
 await js("window.testReq={input:':continue',version:state.version,id:crypto.randomUUID()};api('command',testReq)");
 assert.equal(await js("api('command',testReq).then(r=>r.duplicate)"),true);
 await until('state.session.count===3&&!state.active');
 assert.equal(await js("api('command',{...testReq,id:crypto.randomUUID()}).catch(()=>true)"),true);
 assert.equal(await js("execute(':quit').catch(()=>true)"),true);
 assert.equal(await js("api('export',null,{'X-Version':state.version}).then(b=>b.text()).then(t=>t.includes('Turns: 3'))"),true);
 await call('Page.reload');
 await until("typeof state!=='undefined'&&state?.session?.count===3&&pages.textContent.includes('早安')");
 await js("openPage('debug')");
 await until("$('summary').textContent.length>8");
 await until("!draft.disabled");
 await js(`window.original=state.session.id;panel.close();draft.value='原存档草稿';
  window.realHistory=fetchHistory;
  fetchHistory=async()=>{throw Error('offline')};
  run(':fork 1')`);
 await until('!online&&!syncing&&!pending');
 assert.equal(await js("state.session.id===original&&draft.value==='原存档草稿'"),true);
 await js("fetchHistory=realHistory;sync()");
 await until('state.session.count===1&&!state.active&&!draft.disabled');
 assert.equal(await js("draft.value"),'');
 await js("draft.value='分叉草稿'");
 await js("run(':player 香草')");
 await until("state.session.player==='香草'&&!state.active");
 await js("run(':session load '+window.original)");
 await until("state.session.id===window.original&&state.session.count===3&&!state.active");
 assert.equal(await js("draft.value"),'原存档草稿');
 for(let count=4;count<=16;count++){
  await js("run(':continue')");
  await until('state.session.count==='+count+'&&!state.active&&!syncing');
 }
 await call('Page.reload');
 await until("typeof state!=='undefined'&&state?.session?.count===16&&before===1&&!pages.textContent.includes('早安')");
 await js("story.scrollTop=0");
 await until("before===0&&pages.textContent.includes('早安')&&story.scrollTop>0");
 assert.equal(await js('document.body.scrollWidth<=innerWidth'),true);
 await call('Network.enable');
 const network={latency:0,downloadThroughput:-1,uploadThroughput:-1};
 await call('Network.emulateNetworkConditions',{...network,offline:true});
 await until('!online');
 await call('Network.emulateNetworkConditions',{...network,offline:false});
 await until('online&&state.session.count===16');
 assert.equal(await js("document.querySelector('link[rel=manifest]').href.endsWith('/manifest.webmanifest')"),true);
 await js('navigator.serviceWorker.ready.then(()=>true)');
 assert.equal(await js("caches.keys().then(async keys=>(await (await caches.open(keys[0])).keys()).some(r=>r.url.includes('/api/')))"),false);
 await js("$('logout').click()");
 await until('!state');
 ws.close();
 console.log('Mobile Chrome + TLS offline fixture passed');
}finally{
 fixture.kill();
 browser?.kill();
 await rm(profile,{recursive:true,force:true,maxRetries:8,retryDelay:250});
}
