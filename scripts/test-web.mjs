// Run with Node 22+, Chrome, NEKOS_TEST_TLS and a compiled Rust test binary.
import {spawn} from 'node:child_process';
import {mkdtemp,rm,readFile,writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {once} from 'node:events';
import {connect} from 'node:tls';
import {setTimeout as wait} from 'node:timers/promises';
import assert from 'node:assert/strict';
import {preview} from './adv-preview.mjs';

const profile=await mkdtemp(join(tmpdir(),'nekos-web-'));
const fixture=spawn(process.argv[2],['web_browser_fixture','--ignored','--nocapture']);
let browser, tour;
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
 let heldImage;
 ws.onmessage=({data})=>{
  const msg=JSON.parse(data);
  if(msg.method==='Fetch.requestPaused')heldImage=msg.params.requestId;
  if(calls.has(msg.id)){calls.get(msg.id)(msg);calls.delete(msg.id)}
 };
 async function call(method,params={}){
  const reply=new Promise(resolve=>calls.set(++id,resolve));
  ws.send(JSON.stringify({method,params,id}));
  const msg=await reply;
  if(msg.error)throw Error(msg.error.message);
  return msg.result;
 }
 async function screenshot(name){
  if(!process.env.NEKOS_TEST_SCREENSHOTS)return;
  const {data}=await call('Page.captureScreenshot');
  await writeFile(join(process.env.NEKOS_TEST_SCREENSHOTS,name+'.png'),Buffer.from(data,'base64'));
 }
 async function background(id){
  await until("Array.from(document.querySelectorAll('#adv .adv-bg')).some(img=>!img.hidden&&!img.classList.contains('adv-out')&&img.naturalWidth>0&&new URL(img.src).pathname==='/adv/"+id+".png')");
 }
 async function js(expression){
  const r=await call('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});
  if(r.exceptionDetails)throw Error(r.exceptionDetails.exception?.description??r.exceptionDetails.text);
  return r.result.value;
 }
 async function until(expr){
  for(let i=0;i<150;i++){
   if(await js(expr))return;
   await wait(80);
  }
  throw Error(expr+' '+await js('document.body.innerText'));
 }
 // Drive the shipped module through its DOM. Protocol assertions make independent
 // requests and never need a production global or access to Solid internals.
 await call('Page.enable');
 await call('Page.addScriptToEvaluateOnNewDocument',{source:`
  window.$=id=>document.getElementById(id);
  window.typeDraft=value=>{
   $('draft').value=value;
   $('draft').dispatchEvent(new Event('input',{bubbles:true}));
  };
  window.openPage=id=>{
   $('menu').click();
   document.querySelector('#home [data-page="'+id+'"]').click();
  };
  window.api=async(path,body,headers={})=>{
   const res=await fetch('/api/'+path,{headers:body?{'Content-Type':'application/json'}:headers,
    method:body?'POST':'GET',body:body?JSON.stringify(body):undefined});
   if(!res.ok)throw Error(String(res.status));
   return path==='export'?res.blob():res.json();
  };
  window.execute=async input=>api('command',{input,id:crypto.randomUUID(),version:(await api('state')).version});
  window.connected=()=>$('link')?.dataset.ok==='true';
 `});
 async function viewport(width,height,device){
  const mobile=device==='touch';
  await call('Emulation.setDeviceMetricsOverride',{width,height,mobile,deviceScaleFactor:mobile?2:1});
  await call('Emulation.setTouchEmulationEnabled',{enabled:mobile});
 }
 const touchViewport=(w,h)=>viewport(w,h,'touch');
 const desktop=(w,h)=>viewport(w,h,'desktop');
 async function click(selector){
  const point=await js(`(() => {
   const rect=document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();
   return {x:rect.left+rect.width/2,y:rect.top+rect.height/2};
  })()`);
  for(const type of ['mousePressed','mouseReleased']){
   await call('Input.dispatchMouseEvent',{type,...point,button:'left',clickCount:1});
  }
 }
 async function key(key,code=key){
  for(const type of ['keyDown','keyUp'])await call('Input.dispatchKeyEvent',{type,key,code});
 }
 await desktop(1440,900);
 await call('Page.navigate',{url});
 await until('document.querySelector("#pages button")');
 assert.equal(await js('location.hash+document.cookie'),'');
 assert.equal(await js("fetch('/api/state',{credentials:'omit'}).then(r=>r.status)"),401);
 assert.equal(await js("api('pair',{token:"+JSON.stringify(url.split('#')[1])+"}).catch(()=>true)"),true);
 await js("typeDraft('先写一段');$('send').click()");
 await until("api('state').then(state=>state?.last.status==='failed'&&!draft.disabled)");
 assert.equal(await js('draft.value'),'先写一段');
 await click('#pages button');
 await until("document.querySelector('#scenes button:not(:disabled)')");
 await click('#scenes button');
 await until("api('state').then(state=>state.session?.count===0&&!$('mode').disabled&&!draft.disabled&&!state.active)");
 await js("typeDraft('模式切换保留草稿')");
 await click('#mode');
 await until("$('adv').dataset.ready==='yes'&&$('adv').dataset.complete==='true'");
 assert.equal(await js("navigator.maxTouchPoints===0&&innerWidth===1440"),true);
 await background('living-morning');
 await screenshot('desktop-opening');
 await key('h','KeyH');
 await until("$('adv').classList.contains('adv-hidden')");
 await key('h','KeyH');
 await key('l','KeyL');
 await until("document.querySelector('#adv dialog[open]')");
 await click('#adv .dialog-close');
 await until("document.activeElement===$('adv')");
 await key('ArrowRight');
 await until("document.activeElement===draft&&!$('composer').hidden");
 await key('Escape');
 await until("$('composer').hidden&&draft.value==='模式切换保留草稿'");
 await click('#mode');
 await touchViewport(390,844);
 await js("$('mode').click()");
 await until("$('adv').dataset.ready==='yes'&&$('adv').dataset.turn==='0'");
 await until("document.querySelector('.adv-rotate').offsetHeight>0");
 assert.equal(await js("document.querySelector('.adv-stage').offsetHeight===0&&$('mode').offsetWidth>0"),true);
 await touchViewport(844,390);
 await until("document.querySelector('.adv-stage').offsetHeight>0&&$('adv').dataset.complete==='true'");
 await until("document.querySelector('#adv .adv-bg')?.naturalWidth>0");
 assert.equal(await js("new URL(document.querySelector('#adv .adv-bg').src).pathname"),'/adv/living-morning.png');
 assert.equal(await js("fetch('/adv/../runtime.toml').then(r=>r.status)"),404);
 for (const path of ['/adv/index.html','/adv/manifest.json','/adv/unlisted.png','/adv/unknown.png']) {
  assert.equal(await js("fetch("+JSON.stringify(path)+").then(r=>r.status)"),404);
 }
 const catalog=JSON.parse(await readFile(new URL('../assets/la-soleil/manifest.json',import.meta.url),'utf8'));
 for(const {id} of catalog.backgrounds){
  const path='/adv/'+id+'.png';
  assert.equal(await js("fetch("+JSON.stringify(path)+").then(r=>r.ok&&r.headers.get('content-type')==='image/png')"),true,path);
 }
 assert.equal(await js("document.querySelector('[data-speed]').selectedOptions[0].text"),'标准');
 await js("$('menu').click()");
 for (const [width,height] of [[568,320],[844,390]]) {
  await touchViewport(width,height);
  await until("innerWidth==="+width);
  assert.equal(await js(`(() => {
    const body=panel.querySelector('.dialog-body');
    const last=$('home').lastElementChild.getBoundingClientRect();
    return panel.open&&body.scrollHeight===body.clientHeight&&panel.scrollHeight===panel.clientHeight
      && last.bottom<=body.getBoundingClientRect().bottom&&last.right<=innerWidth;
  })()`),true);
 }
 await js("panel.querySelector('.dialog-close').click()");
 await until('!panel.open');
 await js("document.querySelector('[data-speed]').value='fast';$('mode').click()");
 assert.equal(await js("!story.hidden&&draft.value==='模式切换保留草稿'"),true);
 await js("$('mode').click()");
 await until("story.hidden&&$('adv').dataset.ready==='yes'");
 assert.equal(await js("document.querySelector('[data-speed]').value"),'fast');
 for (const [resize,width,height] of [[desktop,1440,900],[desktop,1920,1080],[touchViewport,1024,768],[touchViewport,568,320],[touchViewport,844,390]]) {
  await resize(width,height);
  assert.equal(await js("navigator.maxTouchPoints>0"),resize===touchViewport);
  await until("$('adv').offsetHeight===innerHeight&&$('composer').hidden");
  assert.equal(await js(`(() => {
    const rect=selector=>document.querySelector(selector).getBoundingClientRect();
    const top=['#menu','.adv-head div','[data-action=history]','#mode'].map(rect);
    const speed=rect('[data-speed]');
    const auto=rect('[data-action=auto]');
    const box=rect('.adv-box');
    return top.every(r=>r.top===top[0].top&&r.bottom===top[0].bottom)
      && speed.top===auto.top&&speed.height===auto.height&&Math.abs(speed.width-auto.width)<1
      && box.left===0&&box.right===innerWidth&&rect('.adv-tools').bottom===innerHeight
      && innerHeight-box.top<125;
  })()`),true);
  assert.equal(await js(`document.querySelector('.adv-tools nav').getBoundingClientRect().right <= $('reply').getBoundingClientRect().left
    && document.querySelector('.adv-head div').getBoundingClientRect().left >= $('menu').getBoundingClientRect().right
    && document.body.scrollWidth<=innerWidth`),true);
 }
 await js("$('reply').click()");
 assert.equal(await js("$('composer').offsetWidth===innerWidth&&$('composer').getBoundingClientRect().bottom===innerHeight"),true);
 assert.equal(await js("!$('composer').hidden&&document.activeElement===draft&&draft.value==='模式切换保留草稿'"),true);
 await js("$('resume').click()");
 assert.equal(await js("$('composer').hidden&&draft.value==='模式切换保留草稿'"),true);
 await js("$('reply').click()");
 await touchViewport(844,225);
 await until("$('draft').getBoundingClientRect().bottom<=innerHeight&&$('send').offsetWidth>0");
 await touchViewport(844,390);
 await js("typeDraft('嘉祥：早安');$('send').click()");
 await until("api('state').then(state=>state?.session?.count===1&&$('pages')?.textContent.includes('欢迎回来'))");
 await until("!draft.disabled&&draft.value===''");
 await until("$('adv').dataset.turn==='1'&&$('adv').dataset.complete==='true'");
 assert.equal(await js("$('composer').hidden&&document.querySelector('#adv .adv-name').textContent==='嘉祥'"),true);
 assert.equal(await js("document.querySelector('#adv .adv-line').textContent"),'早安');
 assert.equal(await js("document.querySelector('#adv .adv-context')"),null);
 await js("document.querySelector('#adv [data-action=advance]').click()");
 await until("$('adv').dataset.page==='1-0'&&$('adv').dataset.complete==='true'");
 assert.equal(await js("document.querySelector('#adv .adv-line').textContent"),'[门铃响了。]');
 await background('shop-day');
 await screenshot('mobile-shop');
 await key('ArrowLeft');
 await until("$('adv').dataset.page==='1-input-0'&&$('adv').dataset.complete==='true'");
 await background('living-morning');
 await screenshot('mobile-input');
 await key('ArrowRight');
 await until("$('adv').dataset.page==='1-0'&&$('adv').dataset.complete==='true'");
 await background('shop-day');
 await js("document.querySelector('#adv [data-action=advance]').click()");
 await until("$('adv').dataset.complete==='true'&&document.querySelector('#adv .adv-line').textContent.includes('欢迎回来')");
 assert.equal(await js("document.querySelector('#adv .adv-name').textContent"),'香草');
 await background('shop-day');
 await desktop(1440,900);
 await screenshot('desktop-shop');
 await touchViewport(568,320);
 await until("innerWidth===568&&document.body.scrollWidth<=innerWidth");
 await screenshot('compact-shop');
 await touchViewport(390,844);
 await until("document.querySelector('.adv-rotate').offsetHeight>0");
 await screenshot('portrait');
 await touchViewport(844,390);
 await until("document.querySelector('.adv-stage').offsetHeight>0");
 assert.equal(await js("$('adv').dataset.page"),'1-1');
 await js("document.querySelector('#adv [data-action=advance]').click()");
 assert.equal(await js("api('state').then(state=>document.activeElement===draft&&state.session.count===1)"),true);
 await js("$('resume').click();openPage('settings');$('size').value='22';$('size').dispatchEvent(new Event('change',{bubbles:true}));panel.close()");
 assert.equal(await js("getComputedStyle(document.querySelector('#adv .adv-line')).fontSize"),'22px');
 await js("$('theme').value='dark';$('theme').dispatchEvent(new Event('change',{bubbles:true}))");
 const dark=await js("getComputedStyle($('adv')).backgroundColor");
 await js("$('theme').value='light';$('theme').dispatchEvent(new Event('change',{bubbles:true}))");
 assert.notEqual(dark,await js("getComputedStyle($('adv')).backgroundColor"));
 await js("document.querySelector('#adv [data-action=hide]').click()");
 assert.equal(await js("$('adv').classList.contains('adv-hidden')"),true);
 await js("document.querySelector('#adv [data-action=advance]').click()");
 assert.equal(await js("$('adv').classList.contains('adv-hidden')"),false);
 await js("$('reply').click();typeDraft(':options');$('send').click()");
 await until("api('state').then(state=>state?.active?.cancel&&!$('cancel').hidden&&state.active.phase!=='处理中')");
 assert.equal(await js("execute(':continue').catch(e=>'busy')"),'busy');
 assert.equal(await js("draft.disabled&&draft.value===':options'"),true);
 await touchViewport(844,225);
 await until("$('cancel').offsetHeight>0&&$('cancel').getBoundingClientRect().bottom<=innerHeight");
 await js("$('cancel').click()");
 await touchViewport(844,390);
 await until("api('state').then(state=>state.last.status==='cancelled'&&!draft.disabled)");
 assert.equal(await js("draft.value"),':options');
 await js("openPage('ideas');$('suggest').click()");
 await until("api('state').then(state=>state?.active?.cancel&&!$('cancel').hidden&&state.active.phase!=='处理中')");
 await call('Page.reload');
 await until("api('state').then(state=>state.active?.cancel&&$('draft')?.disabled)");
 await until("$('adv').dataset.ready==='yes'&&story.hidden");
 await js("$('cancel').click()");
 await until("api('state').then(state=>state.last.status==='cancelled'&&!state.active&&state?.session?.count===1&&!draft.disabled)");
 await js("$('reply').click();document.querySelector('[data-run=\":retry\"]').click()");
 await until("api('state').then(state=>state?.session?.options?.length===1&&!state.active&&!draft.disabled)");
 await js("openPage('ideas')");
 await until("document.querySelector('#options button:not(:disabled)')");
 // Exercise an overflowing list without sending extra commands or changing the saved options.
 await js(`window.scroller=panel.querySelector('.dialog-body');
  for(let i=0;i<8;i++)$('options').append($('options').firstElementChild.cloneNode(true));
  window.headerTop=panel.querySelector('header').getBoundingClientRect().top`);
 assert.equal(await js("scroller.scrollHeight>scroller.clientHeight&&scroller.scrollWidth===scroller.clientWidth"),true);
 const touch=(type,y)=>call('Input.dispatchTouchEvent',{type,touchPoints:y?[{x:300,y}]:[]});
 await touch('touchStart',300);
 for(const y of [274,238,200,160,125])await touch('touchMove',y);
 await touch('touchEnd');
 await until("scroller.scrollTop>0");
 await js("scroller.scrollTop=scroller.scrollHeight");
 assert.equal(await js(`panel.scrollTop===0&&panel.querySelector('header').getBoundingClientRect().top===headerTop
  &&$('options').lastElementChild.getBoundingClientRect().bottom<=scroller.getBoundingClientRect().bottom+1`),true);
 await js(`while($('options').childElementCount>1)$('options').lastElementChild.remove();
  panel.querySelector('.dialog-close').click()`);
 await until('!panel.open');
 await js("openPage('ideas')");
 assert.equal(await js("scroller.scrollTop===0&&scroller.scrollHeight===scroller.clientHeight"),true);
 await js("document.querySelectorAll('#options button')[1].click()");
 await until("draft.value.includes('看看茶具')&&!draft.disabled&&!panel.open&&!$('composer').hidden");
 await js("typeDraft('');openPage('ideas')");
 await until("document.querySelector('#options button:not(:disabled)')");
 await call('Fetch.enable',{patterns:[{urlPattern:'*/api/adv/*',resourceType:'Image'}]});
 await js("document.querySelector('#options button').click()");
 await until('api("state").then(state=>state?.session?.count===2&&!state.active&&!draft.disabled)');
 await until("document.querySelector('#adv .adv-bg[data-private]')?.hidden&&$('adv').dataset.complete==='true'");
 const hint="getComputedStyle(document.querySelector('#adv .adv-art'),'::after').content";
 assert.ok((await js(hint)).includes('等待背景'));
 assert.equal(await js("document.querySelector('#adv .adv-bg.adv-out')"),null);
 await screenshot('mobile-wait');
 assert.ok(heldImage);
 await call('Fetch.failRequest',{requestId:heldImage,errorReason:'Failed'});
 await call('Fetch.disable');
 await until("document.querySelector('#adv .adv-bg[data-private]')?.dataset.failed==='yes'");
 assert.ok((await js(hint)).includes('暂不可用'));
 await screenshot('mobile-missing');
 await js("document.querySelector('#adv [data-action=replay]').click()");
 await until("document.querySelector('#adv .adv-bg[data-private]')?.naturalWidth>0&&$('adv').dataset.complete==='true'");
 const generated=await js("new URL(document.querySelector('#adv .adv-bg[data-private]').src).pathname");
 assert.match(generated,/^\/api\/adv\//);
 assert.equal(await js("fetch('"+generated+"',{credentials:'omit'}).then(r=>r.status)"),401);
 assert.equal(await js("caches.match('"+generated+"').then(Boolean)"),false);
 await screenshot('private-lane');
 await desktop(1440,900);
 await screenshot('desktop-lane');
 // Exercise the same reader with a slow public image, including its preload.
 await call('Network.clearBrowserCache');
 heldImage=undefined;
 await call('Fetch.enable',{patterns:[{urlPattern:'*/adv/kitchen-day.png',resourceType:'Image'}]});
 await js(`import('/adv/replay.js').then(reader=>{
  const root=document.createElement('div');
  root.id='transition';
  Object.assign(root.style,{position:'fixed',inset:'0',zIndex:'100'});
  document.body.append(root);
  window.transitionReader=reader.mountReplay(root,{turns:[
   {turn:1,input:'',body:'[店外的步道。]\\n[走进厨房。]',backgrounds:['${generated}','/adv/kitchen-day.png']}
  ]},'换景',{turn:1,previous:false},{speed:'instant'});
 })`);
 await until("$('transition').querySelector('.adv-bg[data-private]')?.naturalWidth>0");
 await js("transitionReader.goTo(1)");
 await until("$('transition').querySelector('.adv-bg[hidden]')!=null");
 assert.equal(await js("$('transition').querySelector('.adv-out,[data-private]')===null"),true);
 await screenshot('desktop-transition');
 assert.ok(heldImage);
 await call('Fetch.continueRequest',{requestId:heldImage});
 await call('Fetch.disable');
 await until("$('transition').querySelector('.adv-bg')?.naturalWidth>0");
 await screenshot('desktop-kitchen');
 await js("transitionReader.destroy();$('transition').remove();delete window.transitionReader");
 await touchViewport(844,390);
 await js("api('state').then(state=>{window.testReq={input:':continue',version:state.version,id:crypto.randomUUID()};return api('command',testReq)})");
 assert.equal(await js("api('command',testReq).then(r=>r.duplicate)"),true);
 await until('api("state").then(state=>state?.session?.count===3&&!state.active&&!draft.disabled)');
 assert.equal(await js("api('command',{...testReq,id:crypto.randomUUID()}).catch(()=>true)"),true);
 assert.equal(await js("execute(':quit').catch(()=>true)"),true);
 assert.equal(await js("api('state').then(state=>api('export',null,{'X-Version':state.version})).then(b=>b.text()).then(t=>t.includes('Turns: 3'))"),true);
 await call('Page.reload');
 await until("api('state').then(state=>state.session?.count===3&&$('pages')?.textContent.includes('早安'))");
 await js("openPage('debug')");
 await until("$('summary').textContent.length>8");
 await js("Array.from($('views').children).find(b=>b.textContent==='ADV 换景').click()");
 await until("$('summary').textContent.includes('起图 shop-day')");
 await js("$('summary').scrollIntoView({block:'end'})");
 await screenshot('mobile-debug');
 await js("Array.from($('views').children).find(b=>b.textContent==='换景原文').click()");
 await until("$('raw').textContent.includes('shop-day')&&!$('details').hidden");
 await until("!draft.disabled");
 const original=await js("api('state').then(s=>s.session.id)");
 await js("panel.close();$('reply').click();typeDraft('原存档草稿');openPage('saves')");
 await until("document.querySelector('#list button:not(:disabled)')");
 await js(`window.realFetch=fetch;
  window.fetch=(url,...args)=>url==='/api/history'?Promise.reject(Error('offline')):realFetch(url,...args);
  $('turn').value='1';$('fork').click()`);
 await until("!connected()&&!panel.open&&$('notice').textContent.includes('连接中断')");
 assert.equal(await js("$('subtitle').textContent.endsWith('第 3 回合')&&draft.value==='原存档草稿'&&$('adv').dataset.turn==='3'"),true);
 await js("window.fetch=realFetch;window.dispatchEvent(new Event('online'))");
 await until("connected()&&$('subtitle').textContent.endsWith('第 1 回合')&&!draft.disabled");
 assert.equal(await js("fetch('"+generated+"').then(r=>r.status)"),404);
 assert.equal(await js("draft.value"),'');
 await js("$('reply').click();typeDraft('分叉草稿');openPage('player');$('character').value='香草';$('switch').click()");
 await until("$('current').textContent.endsWith('香草')&&!panel.open&&!draft.disabled");
 await js("openPage('saves')");
 await until("document.querySelector('#list button:not(:disabled)')");
 await js(`Array.from($('list').children).find(b=>b.textContent.endsWith('${original.slice(-8)}')).click()`);
 await until("$('adv').dataset.turn==='3'&&story.hidden&&!draft.disabled");
 assert.equal(await js("api('state').then(s=>s.session.id)"),original);
 assert.equal(await js("draft.value"),'原存档草稿');
 for(let count=4;count<=16;count++){
  await js("$('reply').click();document.querySelector('[data-run=\":continue\"]').click()");
  await until("$('adv').dataset.turn==='"+count+"'&&!draft.disabled");
 }
 await call('Page.reload');
 await until("api('state').then(state=>state.session?.count===16&&$('pages')&&!pages.textContent.includes('早安'))");
 await until("$('adv').dataset.turn==='16'&&!$('adv-earlier').disabled");
 await background('shop-day');
 assert.equal(await js("caches.match('/adv/shop-day.png').then(Boolean)"),false);
 await desktop(1440,900);
 const log="document.querySelector('#adv [data-action=history]').click()";
 await js(log);
 assert.equal(await js("$('adv-earlier').closest('dialog').open"),true);
 assert.equal(await js(`(() => {
  const body=document.querySelector('#adv dialog[open] .dialog-body');
  return body.scrollTop>0&&body.scrollTop+body.clientHeight>=body.scrollHeight-1;
 })()`),true);
 const atEnd=await js("document.querySelector('#adv dialog[open] .dialog-body').scrollTop");
 await call('Input.dispatchMouseEvent',{type:'mouseWheel',x:720,y:450,deltaX:0,deltaY:-180});
 await until("document.querySelector('#adv dialog[open] .dialog-body').scrollTop<"+atEnd);
 await click('#adv-earlier');
 await until("$('adv-earlier').disabled&&$('adv').dataset.turn==='1'");
 assert.equal(await js("$('adv').dataset.page"),'1-input-0');
 await js(log);
 await js("$('adv-latest').click()");
 await js(log);
 assert.equal(await js("document.querySelector('#adv dialog[open]').textContent.split('嘉祥：早安').length"),2);
 await js("document.querySelector('#adv [data-page-index]').click()");
 await until("$('adv').dataset.turn==='0'");
 await js(log);
 await js("$('adv-latest').click()");
 await until("$('adv').dataset.turn==='16'");
 assert.equal(await js("document.body.scrollWidth<=innerWidth"),true);
 await js("$('mode').click()");
 await touchViewport(390,844);
 await call('Page.reload');
 await until("api('state').then(state=>state.session?.count===16&&$('pages')&&!pages.textContent.includes('早安')&&$('subtitle').textContent.endsWith('第 16 回合')&&!story.hidden)");
 await js("story.scrollTop=0");
 await until("pages.textContent.includes('早安')&&story.scrollTop>0");
 assert.equal(await js('document.body.scrollWidth<=innerWidth'),true);
 await call('Network.enable');
 const network={latency:0,downloadThroughput:-1,uploadThroughput:-1};
 await call('Network.emulateNetworkConditions',{...network,offline:true});
 await until('!connected()');
 await call('Network.emulateNetworkConditions',{...network,offline:false});
 await until('api("state").then(state=>connected()&&state?.session?.count===16)');
 assert.equal(await js("document.querySelector('link[rel=manifest]').href.endsWith('/manifest.webmanifest')"),true);
 await js('navigator.serviceWorker.ready.then(()=>true)');
 assert.equal(await js("caches.keys().then(async keys=>(await (await caches.open(keys[0])).keys()).some(r=>r.url.includes('/api/')))"),false);
 assert.equal(await js("caches.match('/adv/replay.js').then(Boolean)"),true);
 assert.equal(await js("caches.match('/dialog.css').then(Boolean)"),true);
 await touchViewport(844,390);
 await js("$('mode').click()");
 await until("$('adv').dataset.ready==='yes'");
 await js("openPage('saves')");
 await until("document.querySelector('#scenes button:not(:disabled)')");
 await js("$('scenes').lastElementChild.click()");
 await until("api('state').then(state=>state.session?.count===0&&!$('adv-empty').hidden&&!draft.disabled)");
 assert.equal(await js("$('adv').childElementCount===0&&story.hidden"),true);
 await js("document.querySelector('[data-run=\":continue\"]').click()");
 await until("api('state').then(state=>state?.session?.count===1&&$('adv').dataset.turn==='1'&&!draft.disabled)");
 await js("openPage('settings');$('logout').click()");
 await until("!connected()&&!$('draft').value&&!$('adv').childElementCount");
 assert.equal(await js("$('adv').childElementCount===0&&!$('draft').value"),true);
 assert.equal(await js("fetch('/api/state').then(r=>r.status)"),401);

 await until("document.querySelector('#pages .intro')?.textContent.includes('配对链接')");
 assert.equal(await js("$('notice').hidden&&$('composer').hidden"),true);
 await desktop(1440,900);
 assert.equal(await js("document.body.scrollWidth<=innerWidth"),true);

 // The independent preview must render the same controls without the Web service.
 tour=await preview({scene:'la-soleil-sunday'});
 await call('Page.navigate',{url:tour.url});
 await until("document.querySelector('#adv .adv-bg')?.naturalWidth>0");
 assert.equal(await js("new URL(document.querySelector('.adv-bg').src).pathname"),'/assets/living-dawn.png');
 await js("document.querySelector('[data-action=advance]').click()");
 await until("$('adv').dataset.complete==='true'");
 await js("document.querySelector('[data-action=advance]').click()");
 await until("$('adv').dataset.index==='1'");
 await key('ArrowLeft');
 assert.equal(await js("$('adv').dataset.index==='0'&&$('adv').dataset.complete==='true'"),true);
 assert.equal(await js("navigator.serviceWorker.getRegistrations().then(r=>r.length)"),0);
 ws.close();
 console.log('Web client Chrome + TLS offline fixture passed');
}finally{
 tour?.server.close();
 fixture.kill();
 browser?.kill();
 await rm(profile,{recursive:true,force:true,maxRetries:8,retryDelay:250});
}
