/// <reference types="vite/client" />
// Run with Node 22+, Chrome, NEKOS_TEST_TLS and a compiled Rust test binary.
import {spawn, type ChildProcessWithoutNullStreams} from 'node:child_process';
import {mkdtemp,readFile,rm,writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {once} from 'node:events';
import {connect} from 'node:tls';
import {setTimeout as wait} from 'node:timers/promises';
import assert from 'node:assert/strict';
import {preview} from './adv-preview.ts';
import {checkPortraitCatalog} from './adv-portraits.ts';
import type {JSHandle, Page, Route} from 'playwright-core';
import {withBrowser, type BrowserSession} from './browser.ts';
import {checkWorkspaceChange} from './test-web-workspace.ts';

import type {HistoryPage, Snapshot} from '../web/protocol/boundary.ts';
import {phraseTime, plan as speechPlan} from '../web/adv/speech.ts';

type Command = {input:string; id:string; version:string}
type State = Pick<Snapshot,'version'|'active'|'last'|'readyBackgrounds'|'pendingBackgrounds'> & {
 session:(Pick<NonNullable<Snapshot['session']>,'id'|'count'> & {options:unknown[]|null}) | null
}
type Replay = typeof import('../web/adv/replay.ts')

// Playwright holds this object in the document. Getters follow DOM replacements
// without relying on window properties implicitly generated from element IDs.
function webControls() {
 function element(id:string) {
  const node=document.getElementById(id);
  if(!node)throw Error('Missing #'+id);
  return node;
 }
 function dialog(id:string) {
  const node=element(id);
  if(!(node instanceof HTMLDialogElement))throw Error('Expected dialog #'+id);
  return node;
 }
 function button(id:string) {
  const node=element(id);
  if(!(node instanceof HTMLButtonElement))throw Error('Expected button #'+id);
  return node;
 }
 function field(id:string) {
  const node=element(id);
  if(!(node instanceof HTMLTextAreaElement))throw Error('Expected textarea #'+id);
  return node;
 }
 function select(id:'size'|'theme', value:string) {
  const node=element(id);
  if(!(node instanceof HTMLSelectElement))throw Error('Expected select #'+id);
  node.value=value;
  node.dispatchEvent(new Event('change',{bubbles:true}));
 }
 function typeDraft(value:string) {
  const draft=field('draft');
  draft.value=value;
  draft.dispatchEvent(new Event('input',{bubbles:true}));
 }
 function openPage(id:'settings'|'ideas'|'saves'|'debug'|'player') {
  const shortcut=document.querySelector<HTMLElement>('#composer [data-page="'+id+'"]');
  if(shortcut?.offsetWidth){shortcut.click();return}
  button('menu').click();
  document.querySelector<HTMLElement>('#home [data-page="'+id+'"]')!.click();
 }
 // Make independent requests through this page's cookie jar, including tests
 // of rejected commands. Only successful JSON replies are read as service data.
 async function read(path:'state'|'history'|'export',headers:Record<string,string>={}) {
  const res=await fetch('/api/'+path,{headers});
  if(!res.ok)throw Error(path+' '+res.status);
  return res;
 }
 const state=async():Promise<State>=>(await read('state')).json();
 const command=async(input:string):Promise<Command>=>({input,id:crypto.randomUUID(),version:(await state()).version});
 const send=(body:Command)=>fetch('/api/command',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)});
 const execute=async(input:string)=>(await send(await command(input))).status;
 const exported=async()=>(await read('export',{'X-Version':(await state()).version})).text();
 const firstTurn=async():Promise<HistoryPage>=>
  (await read('history',{'X-Version':(await state()).version,'X-Before':'1'})).json();
 const realFetch=window.fetch;
 return {
  element, dialog, button, field, select, typeDraft, openPage, state, command, send, execute, exported, firstTurn,
  get draft(){return field('draft')},
  get panel(){return dialog('panel')},
  get story(){return element('story')},
  get pages(){return element('pages')},
  get adv(){return element('adv')},
  get composer(){return element('composer')},
  connected:()=>document.getElementById('link')?.dataset.ok==='true',
  failHistory(){
   window.fetch=(url,...args)=>url==='/api/history'?Promise.reject(Error('offline')):realFetch(url,...args);
  },
  reconnect(){
   window.fetch=realFetch;
   window.dispatchEvent(new Event('online'));
  }
 };
}

type Controls = ReturnType<typeof webControls>
type Web = JSHandle<Controls>
type WaitForState = (condition:(c:Controls)=>boolean|Promise<boolean>) => Promise<void>

async function pairingUrl(fixture: ChildProcessWithoutNullStreams) {
 let log='';
 for await(const chunk of fixture.stderr.iterator({destroyOnReturn:false})){
  log+=chunk;
  const found=log.match(/https:\/\/127\.0\.0\.1:18443\/#\w{64}/);
  if(found){fixture.stderr.resume();return found[0]}
 }
 throw Error(log);
}

async function checkTls() {
 assert(process.env.NEKOS_TEST_TLS,'Set NEKOS_TEST_TLS to the test certificate directory')
 const ca=await readFile(join(process.env.NEKOS_TEST_TLS,'root.crt'));
 for(const [protocols,expected] of [
  [['http/1.1','h2'],'h2'], [['http/1.1'],'http/1.1'], [undefined,false]
 ] as const){
  const tls=connect({host:'127.0.0.1',port:18443,ca,ALPNProtocols:protocols&&[...protocols]});
  tls.setTimeout(10000,()=>tls.destroy(Error('TLS fixture timed out')));
  try {
   await once(tls,'secureConnect');
   assert.equal(tls.getProtocol(),'TLSv1.3');
   assert.equal(tls.getCipher().standardName,'TLS_AES_256_GCM_SHA384');
   assert.equal(tls.alpnProtocol,expected);
   if(expected!=='h2'){
    tls.write('GET /api/state HTTP/1.1\r\nHost: 127.0.0.1:18443\r\nConnection: close\r\n\r\n');
    let reply='';
    for await(const bytes of tls)reply+=bytes;
    assert.match(reply,/^HTTP\/1\.1 401 /);
   }
  } finally {
   tls.destroy();
  }
 }
}

const imageGates=await mkdtemp(join(tmpdir(),'nekos-web-images-'));
const fixture=spawn(process.argv[2],['web_browser_fixture','--ignored','--nocapture'],{
 windowsHide:true,env:{...process.env,NEKOS_TEST_IMAGE_GATES:imageGates}
});
await once(fixture,'spawn');
const interrupt=new AbortController();
process.once('SIGINT',()=>interrupt.abort());
try {
 const url=await pairingUrl(fixture);
 await checkTls();
 await withBrowser(browser=>exercise(url,browser),{signal:interrupt.signal,ignoreHTTPSErrors:true});
 console.log('Web client Chrome + TLS offline fixture passed');
} finally {
 if(fixture.exitCode===null&&fixture.signalCode===null){
  const closed=once(fixture,'close');
  fixture.kill();
  await closed;
 }
 await rm(imageGates,{recursive:true,force:true});
}

async function exercise(url:string,{page,cdp,setViewport,errors}:BrowserSession) {
 async function screenshot(name:string){
  if(!process.env.NEKOS_TEST_SCREENSHOTS)return;
  // Capture in the same CDP session that set the device scale on this live page.
  const {data}=await cdp.send('Page.captureScreenshot',{format:'png'});
  await writeFile(join(process.env.NEKOS_TEST_SCREENSHOTS,name+'.png'),Buffer.from(data,'base64'));
 }
 let web!:Web;
 async function visit(target?:string){
  await web?.dispose();
  if(target) await page.goto(target);
  else await page.reload();
  web=await page.evaluateHandle(webControls);
 }
 async function poll(read:()=>Promise<boolean>,description=String(read)) {
  // Keep the page's CSP. Poll from Node so async API checks finish before the next read.
  const deadline=performance.now()+12000;
  do {
   if(await read())return;
   await wait(80);
  } while(performance.now()<deadline);
  throw Error([description,await page.locator('body').innerText(),...errors.pageErrors].join('\n'));
 }
 const until:WaitForState=condition=>poll(()=>web.evaluate(condition),String(condition));
 async function background(id:string){
  await poll(()=>page.evaluate(path=>Array.from(document.querySelectorAll<HTMLImageElement>('#adv .adv-bg'))
   .some(img=>!img.hidden&&!img.classList.contains('adv-out')&&img.naturalWidth>0&&new URL(img.dataset.source ?? img.src).pathname===path),'/adv/'+id+'.png'));
 }
 const touchViewport=(width:number,height:number)=>setViewport(width,height,{mobile:true,dpr:2});
 const desktop=setViewport;
 await desktop(1440,900);
 // Visiting the root first turns the pairing link into a same-document navigation.
 await visit(new URL('/',url).href);
 await until(()=>!!document.querySelector<HTMLElement>("#story-connect"));
 await visit(url);
 await until(()=>!!document.querySelector<HTMLElement>("#pages .intro [data-variant=primary]"));
 assert.equal(await page.evaluate(()=>location.hash+document.cookie),'');
 assert.equal(await page.evaluate(()=>fetch('/api/state',{credentials:'omit'}).then(r=>r.status)),401);
 assert.equal(await page.evaluate(async token=>(await fetch('/api/pair',{
  method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({token})
 })).status,new URL(url).hash.slice(1)),403);
 assert.equal(await web.evaluate(c=>c.composer.hidden&&c.button('mode').disabled),true);
 await screenshot('desktop-start');
 const publicContent=await page.evaluate(async()=>{
  const res=await fetch('/content.json');
  const data:{notice:string; portraits:unknown; idleBottom:number|null}=await res.json();
  return {cache:res.headers.get('cache-control'),data};
 });
 assert.equal(publicContent.cache,'no-store');
 assert.deepEqual(Object.keys(publicContent.data).sort(),['idleBottom','notice','portraits']);
 assert(!Object.hasOwn(publicContent.data.portraits as object,'expressionTracks'))
 const dynamic=process.env.NEKOS_TEST_EMOTE==='1';
 const automaticModels:string[]=[]
 const fixedRequests:string[]=[]
 const trackModels=(request:{url():string})=>{
  const path=new URL(request.url()).pathname
  if(path.startsWith('/api/adv/idle/v1/'))automaticModels.push(path)
  if(path.startsWith('/api/adv/actors/v1/')||/^\/adv\/[^/]+\.png$/.test(path))fixedRequests.push(path)
 }
 page.on('request',trackModels)
 assert.equal(publicContent.data.idleBottom!==null,dynamic);
 const {canvas,actors}=checkPortraitCatalog(publicContent.data.portraits);
 const catalog:{backgrounds:{id:string}[]}=JSON.parse(await readFile(new URL('../content/nekopara/assets/backgrounds/manifest.json',import.meta.url),'utf8'));
 const expectedImages=[...catalog.backgrounds.map(b=>'/adv/'+b.id+'.png'),...actors.map(a=>'/api/adv/actors/v1/'+a.id+'.png')].sort()
 async function checkModels(mobile:boolean){
  if(!dynamic){assert.equal(automaticModels.length,0);return}
  await poll(async()=>automaticModels.filter(p=>!p.endsWith('.js')).length>=actors.length,'all idle models')
  assert.deepEqual(automaticModels.filter(p=>!p.endsWith('.js')).sort(),actors.map(a=>'/api/adv/idle/v1/'+a.id+(mobile?'.psb.gz':'.psb')).sort())
  assert.equal(automaticModels.filter(p=>p.endsWith('.js')).length,1)
 }
 assert.equal(await page.evaluate(()=>fetch('/api/adv/actors/v1/azuki.png',{credentials:'omit'}).then(r=>r.status)),401)
 assert.equal(await page.evaluate(()=>fetch('/api/adv/actors/v1/azuki.png').then(r=>r.status)),200)
 fixedRequests.length=0
 assert.equal(publicContent.data.notice,(await readFile(new URL('../content/nekopara/NOTICE.md',import.meta.url),'utf8')).trim());
 await page.locator('#menu').click();
 await page.locator('#home [data-page=guide]').click();
 await page.locator('#content-notice').waitFor();
 assert.equal(await page.locator('#content-notice').innerText(),publicContent.data.notice);
 for (const [width,height] of [[1440,900],[820,1024],[390,844],[844,390]]){
  if(width!==1440) await touchViewport(width,height);
  await poll(()=>page.evaluate(target=>innerWidth===target,width));
  assert(await page.locator('#content-notice').evaluate(el=>el.scrollWidth<=el.clientWidth));
  await screenshot('notice-'+width);
 }
 await desktop(1440,900);
 await page.keyboard.press('Escape');
 await until(c=>!c.panel.open);

 await page.locator('#pages button').first().click();
 await until(()=>!!document.querySelector<HTMLElement>('#scenes button:not(:disabled)'));
 await page.locator('#scenes button').first().click();
 await until(c=>c.state().then(state=>state.session?.count===0&&!c.button('mode').disabled&&!c.draft.disabled&&!state.active));
 assert.equal(await web.evaluate(c=>c.state().then(s=>!document.body.innerText.includes(s.session!.id.slice(-8)))),true);
 await web.evaluate(c=>c.typeDraft('模式切换保留草稿'));
 assert.equal(automaticModels.length,0);
 await page.locator('#mode').click();
 await until(c=>c.adv.dataset.ready==='yes'&&c.adv.dataset.complete==='true');
 const clock=page.locator('#adv .adv-head time');
 assert.equal(await clock.innerText(),'9 月 4 日 08:00');
 assert.equal(await clock.getAttribute('datetime'),'2026-09-04T08:00:00+09:00');
 assert.equal(await page.locator('#adv-ideas svg, [data-page=ideas] svg').count(),0);
 assert.equal(await page.locator('.adv-who.is-narration').evaluate(el=>getComputedStyle(el,'::before').content),'none');
 assert.equal(await page.evaluate(()=>navigator.maxTouchPoints===0&&innerWidth===1440),true);
 await background('living-morning');
 await poll(async()=>fixedRequests.length>=expectedImages.length,'desktop pack preload')
 assert.deepEqual([...fixedRequests].sort(),expectedImages)
 await checkModels(false)
 await screenshot('desktop-opening');
 await page.locator('#adv [data-action=guide]').click();
 await until(c=>c.dialog('adv-guide').open&&!!c.dialog('adv-guide').querySelector<HTMLElement>('kbd'));
 assert.equal(await page.locator('#adv-guide').getAttribute('data-theme'),'adv');
 await screenshot('desktop-reading-help');
 await page.keyboard.press('Escape');
 await until(c=>!c.dialog('adv-guide').open&&document.activeElement===c.adv);
 await page.keyboard.press('h');
 await until(c=>c.adv.classList.contains('adv-hidden'));
 await page.keyboard.press('h');
 await page.keyboard.press('l');
 await until(()=>!!document.querySelector<HTMLElement>('#adv dialog[open]'));
 assert.equal(await page.locator('#adv-log').getAttribute('data-theme'),'adv');
 await page.locator('#adv-log [data-action=close]').click();
 await until(c=>document.activeElement===c.adv);
 await page.keyboard.press('ArrowRight');
 await until(c=>document.activeElement===c.draft&&!c.composer.hidden);
 await page.keyboard.press('Escape');
 await until(c=>c.composer.hidden&&c.draft.value==='模式切换保留草稿');
 await page.locator('#mode').click();
 await touchViewport(390,844);
 await web.evaluate(c=>c.button('mode').click());
 await until(c=>c.adv.dataset.ready==='yes'&&c.adv.dataset.turn==='0');
 await until(()=>document.querySelector<HTMLElement>('.adv-rotate')!.offsetHeight>0);
 assert.equal(await web.evaluate(c=>document.querySelector<HTMLElement>('.adv-stage')!.offsetHeight===0&&c.button('mode').offsetWidth>0),true);
 await touchViewport(844,390);
 await until(c=>document.querySelector<HTMLElement>('.adv-stage')!.offsetHeight>0&&c.adv.dataset.complete==='true');
 await until(()=>(document.querySelector<HTMLImageElement>('#adv .adv-bg')?.naturalWidth??0)>0);
 assert.equal(await page.evaluate(()=>new URL(document.querySelector<HTMLImageElement>('#adv .adv-bg')!.dataset.source!).pathname),'/adv/living-morning.png');
 assert.equal(await page.evaluate(()=>fetch('/adv/../runtime.toml').then(r=>r.status)),404);
 for (const path of ['/adv/index.html','/adv/manifest.json','/adv/unlisted.png','/adv/unknown.png']) {
  assert.equal(await page.evaluate(path=>fetch(path).then(r=>r.status),path),404);
 }
 for(const {id} of catalog.backgrounds){
  const path='/adv/'+id+'.png';
  assert.equal(await page.evaluate(async path=>{
   const response=await fetch(path)
   await response.body?.cancel()
   return response.ok&&response.headers.get('content-type')==='image/png'
  },path),true,path);
 }
 assert.equal(await page.evaluate(()=>document.querySelector<HTMLSelectElement>('[data-speed]')!.selectedOptions[0].text),'标准');
 await web.evaluate(c=>c.button('menu').click());
 assert.equal(await page.locator('#panel').getAttribute('data-theme'),'adv');
 for (const [width,height] of [[568,320],[844,390]]) {
  await touchViewport(width,height);
  await poll(()=>page.evaluate(target=>innerWidth===target,width));
  assert.equal(await web.evaluate(({panel,element})=>{
    const body=panel.querySelector('[data-scroll-area]')!;
    const last=element('home').lastElementChild!.getBoundingClientRect();
    return panel.open&&body.scrollHeight===body.clientHeight&&panel.scrollHeight===panel.clientHeight
      && last.bottom<=body.getBoundingClientRect().bottom&&last.right<=innerWidth;
  }),true);
 }
 await page.locator('#home [data-page=saves]').click();
 await page.locator('#saves [role=tab][aria-selected=true]').waitFor();
 const tabs=page.locator('#saves [role=tab]');
 await tabs.first().focus();
 for(const [key,target] of [['ArrowRight','new'],['End','fork'],['Home','load']]) {
  await page.keyboard.press(key);
  await poll(()=>page.evaluate(tab=>{
   const active=document.activeElement;
   const id=active?.getAttribute('aria-controls');
   return !!id&&!!active?.matches('#saves [role=tab][aria-selected=true][data-save-page='+tab+']')
     &&!!document.getElementById(id)?.offsetWidth;
  },target));
 }
 await page.locator('#panel [data-action=return]').click();
 await until(c=>!c.element('home').hidden);
 await web.evaluate(c=>c.panel.querySelector<HTMLButtonElement>('[data-action=close]')!.click());
 await until(c=>!c.panel.open);
 await page.locator('[data-speed]').selectOption('fast');
 await page.locator('#mode').click();
 assert.equal(await web.evaluate(c=>!c.story.hidden&&c.draft.value==='模式切换保留草稿'),true);
 await web.evaluate(c=>c.button('mode').click());
 await until(c=>c.story.hidden&&c.adv.dataset.ready==='yes');
 assert.equal(await page.evaluate(()=>document.querySelector<HTMLSelectElement>('[data-speed]')!.value),'fast');
 for (const [resize,width,height] of [[desktop,1440,900],[desktop,1920,1080],[touchViewport,1024,768],[touchViewport,568,320],[touchViewport,844,390]] as const) {
  await resize(width,height);
  assert.equal(await page.evaluate(()=>navigator.maxTouchPoints>0),resize===touchViewport);
  assert.equal(await page.evaluate(()=>devicePixelRatio),resize===touchViewport?2:1);
  await until(c=>c.adv.offsetHeight===innerHeight&&c.composer.hidden);
  const layout=await page.evaluate(() => {
    const rect=(selector:string)=>document.querySelector(selector)!.getBoundingClientRect();
    const top=['#menu','.adv-head div','[data-action=history]','#mode'].map(rect);
    const speed=rect('[data-speed]');
    const auto=rect('[data-action=auto]');
    const box=rect('.adv-box');
    const line=rect('.adv-line'),tools=rect('.adv-tools'),name=rect('.adv-who');
    return {top:top.map(r=>[r.top,r.bottom]),speed:[speed.top,speed.height,speed.width],
      auto:[auto.top,auto.height,auto.width],box:[box.left,box.right,innerHeight-box.top],
      bottom:box.bottom,tools:tools.bottom,icons:rect('[data-action=auto] svg').width,
      separate:tools.left>=name.right&&line.top>=tools.bottom-1&&line.bottom<=box.bottom,
      size:parseFloat(getComputedStyle(document.querySelector('.adv-line')!).fontSize)};
  });
  assert.ok(layout.top.every(([y,b])=>y===layout.top[0][0]&&b===layout.top[0][1]), JSON.stringify(layout));
  assert.equal(await clock.isVisible(),true);
  assert.equal(await page.evaluate(()=>['.adv-head div','.adv-title'].every(q=>{
    const el=document.querySelector(q)!;
    return el.scrollWidth<=el.clientWidth && el.scrollHeight<=el.clientHeight;
  })),true);
  assert.deepEqual(layout.speed.slice(0,2),layout.auto.slice(0,2));
  // Compact buttons hide their icons. The native speed selector keeps its arrow.
  if(layout.icons)assert.ok(Math.abs(layout.speed[2]-layout.auto[2])<1,JSON.stringify(layout));
  else assert.ok(layout.speed[2]>=layout.auto[2]&&layout.speed[2]>=44,JSON.stringify(layout));
  if(width>=1024){
   assert.ok(layout.box[2]<height*.28,JSON.stringify(layout));
   assert.ok(layout.size>=(width===1920?26:20),JSON.stringify(layout));
  }else{
   assert.ok(layout.box[2]<125, JSON.stringify(layout));
  }
  assert.deepEqual(layout.box.slice(0,2),[0,width]);
  assert.ok(layout.separate&&layout.bottom===height,JSON.stringify(layout));
  const band=await page.locator('.adv-box').boundingBox();
  await page.locator('#reply').click();
  assert.equal(await page.locator('#composer [data-page=ideas] svg').count(),0);
  await page.locator('#draft').fill('');
  assert.equal(await web.evaluate(({draft})=>{
    const prompt=getComputedStyle(draft,'::placeholder'),input=getComputedStyle(draft);
    return draft.matches(':placeholder-shown')&&draft.scrollHeight===draft.clientHeight
      &&parseFloat(prompt.fontSize)<parseFloat(input.fontSize)&&prompt.lineHeight===input.lineHeight;
  }),true);
  assert.deepEqual(await page.locator('#composer').boundingBox(),band);
  await page.locator('#draft').fill('一行长草稿。\n'.repeat(12));
  assert.deepEqual(await page.locator('#composer').boundingBox(),band);
  assert.equal(await web.evaluate(({draft,element})=>draft.getBoundingClientRect().top >= element('author').getBoundingClientRect().bottom
   && draft.scrollHeight>draft.clientHeight && draft.getBoundingClientRect().bottom<=innerHeight),true);
  await web.evaluate(c=>c.draft.setSelectionRange(2,5));
  await page.locator('#reply-history').click();
  assert.equal(await page.locator('#adv-log [aria-current=page]').isVisible(),true);
  await page.locator('#adv-log [data-action=close]').click();
  await until(c=>document.activeElement===c.draft);
  assert.deepEqual(await web.evaluate(c=>[c.draft.selectionStart,c.draft.selectionEnd]),[2,5]);
  await page.locator('#draft').fill('模式切换保留草稿');
  await page.locator('#composer [data-page=ideas]').click();
  assert.equal(await page.locator('.adv-line').isVisible(),true);
  assert.deepEqual(await page.locator('.adv-box').boundingBox(),band);
  assert.equal(await page.locator('#composer').isVisible(),false);
  await page.locator('#stage-choices [data-action=close]').click();
  await page.locator('#resume').click();
  assert.equal(await web.evaluate(({button})=>document.querySelector('.adv-tools nav')!.getBoundingClientRect().right <= button('reply').getBoundingClientRect().left
    && document.querySelector('.adv-head div')!.getBoundingClientRect().left >= button('menu').getBoundingClientRect().right
    && document.body.scrollWidth<=innerWidth),true);
 }
 await web.evaluate(c=>c.button('reply').click());
 assert.equal(await web.evaluate(c=>c.composer.offsetWidth===innerWidth&&c.composer.getBoundingClientRect().bottom===innerHeight),true);
 assert.equal(await web.evaluate(c=>!c.composer.hidden&&document.activeElement===c.draft&&c.draft.value==='模式切换保留草稿'),true);
 await web.evaluate(c=>c.button('resume').click());
 assert.equal(await web.evaluate(c=>c.composer.hidden&&c.draft.value==='模式切换保留草稿'),true);
 await web.evaluate(c=>c.button('reply').click());
 await touchViewport(844,225);
 await until(c=>c.draft.getBoundingClientRect().bottom<=innerHeight&&c.button('send').offsetWidth>0);
 await touchViewport(390,844);
 await until(c=>!c.adv.inert&&c.composer.hidden);
 await page.locator('.adv-rotate button').click();
 assert.equal(await page.locator('#draft').inputValue(),'模式切换保留草稿');
 await touchViewport(844,390);
 await page.locator('#mode').click();
 await page.locator('#reply').click();
 await page.locator('#draft').fill('嘉祥：早安');
 // Delay the committed history so even a fast offline turn exercises the
 // acceptance preview. It must not advance or enter the history on its own.
 const releaseTurn=Promise.withResolvers<void>();
 await page.route('**/api/history',async route=>{
  await releaseTurn.promise;
  await route.continue();
 },{times:1});
 try {
  await page.keyboard.press('Control+Enter');
  await until(c=>c.composer.hidden&&c.draft.disabled&&document.querySelector<HTMLElement>('#adv [data-pending-reply]')?.textContent==='早安');
  assert.equal(await page.locator('#adv .adv-name').innerText(),'嘉祥');
  assert.equal(await page.locator('#turn-1').count(),0);
  await page.keyboard.press('ArrowRight');
  await screenshot('mobile-pending-reply');
  await page.locator('#adv [data-action=history]').click();
  assert.equal(await page.locator('#adv-log [data-kind=input]').count(),0);
  await page.locator('#adv-log [data-action=close]').click();
  await until(()=>document.querySelector<HTMLElement>('#adv [data-pending-reply]')?.textContent==='早安');
 } finally { releaseTurn.resolve() }
 await until(c=>c.state().then(state=>state.session?.count===1&&document.getElementById('pages')?.textContent.includes('欢迎回来')===true));
 await until(c=>!c.draft.disabled&&c.draft.value==='');
 await until(c=>c.adv.dataset.page==='1-input-0'&&c.adv.dataset.complete==='true');
 assert.equal(await page.locator('[data-pending-reply]').count(),0);
 // Finish the prediction after the turn has been published. The open SSE
 // connection must wake the reader without a page change or command.
 const initial=await web.evaluate(c=>c.state());
 assert.deepEqual(initial.readyBackgrounds,[]);
 const predictedResponse=page.waitForResponse(r=>/\/api\/adv\/[a-f0-9-]+$/.test(r.url())&&r.request().resourceType()==='image');
 await writeFile(join(imageGates,'forecast'),'ready');
 const predicted=await predictedResponse;
 const forecast=new URL(predicted.url()).pathname;
 assert.deepEqual(initial.pendingBackgrounds,[forecast]);
 assert.equal(predicted.status(),200);
 assert.equal(predicted.headers()['cache-control'],'no-store');
 const withForecast=await web.evaluate(c=>c.state());
 assert.deepEqual(withForecast.pendingBackgrounds,[]);
 assert.equal(withForecast.version,initial.version);
 assert.deepEqual(withForecast.readyBackgrounds,[{src:forecast,predicted:true}]);
 assert.equal(await page.locator('#adv .adv-bg[data-private]').count(),0);
 await background('living-morning');
 await screenshot('mobile-forecast');
 // No new model downloads on first appearance.
 assert.equal(await page.locator('#adv .adv-actor').count(),0)
 await checkModels(false)
 assert.equal(await clock.innerText(),'9 月 4 日 08:01');
 assert.equal(await web.evaluate(c=>c.composer.hidden&&document.querySelector<HTMLElement>('#adv .adv-name')!.textContent==='嘉祥'),true);
 assert.equal(await page.evaluate(()=>document.querySelector<HTMLElement>('#adv .adv-line')!.textContent),'早安');
 assert.equal(await page.evaluate(()=>document.querySelector<HTMLElement>('#adv .adv-context')),null);
 // The prediction is absent from the actual route. The first change belongs
 // to the body page, after the player's line, and comes from committed history.
 assert.deepEqual(await web.evaluate(async c=>(await c.firstTurn()).turns[0].transitions),[null,'travel',null]);
 await page.locator('#adv [data-action=advance]').click();
 await until(c=>{
  const art=c.adv.querySelector('.adv-art')!;
  const black=Number(getComputedStyle(art,'::before').opacity);
  return c.adv.dataset.page==='1-0'&&black>0.1&&black<1&&!!art.querySelector('.adv-bg:not([hidden])');
 });
 await screenshot('mobile-travel');
 await until(c=>c.adv.dataset.page==='1-0'&&c.adv.dataset.complete==='true');
 assert.equal(await clock.getAttribute('datetime'),await page.locator('#turn-1 .turn-meta time').getAttribute('datetime'));
 assert.equal(await page.evaluate(()=>document.querySelector<HTMLElement>('#adv .adv-line')!.textContent),'门铃响了。');
 await background('shop-day');
 await screenshot('mobile-shop');
 await page.keyboard.press('ArrowLeft');
 await until(c=>c.adv.dataset.page==='1-input-0'&&c.adv.dataset.complete==='true');
 await background('living-morning');
 await screenshot('mobile-input');
 await page.keyboard.press('ArrowRight');
 await until(c=>c.adv.dataset.page==='1-0'&&c.adv.dataset.complete==='true');
 await background('shop-day');
 await page.evaluate(()=>document.querySelector<HTMLButtonElement>('#adv [data-action=advance]')!.click());
 await until(c=>c.adv.dataset.complete==='true'&&document.querySelector<HTMLElement>('#adv .adv-line')!.textContent.includes('欢迎回来'));
 assert.equal(await page.evaluate(()=>document.querySelector<HTMLElement>('#adv .adv-name')!.textContent),'香草');
 await poll(()=>page.evaluate(({width,height})=>{
  const actor=document.querySelector<HTMLImageElement>('#adv img.adv-actor[data-actor=vanilla], #adv .adv-actor[data-actor=vanilla] img');
  return actor?.naturalWidth===width&&actor.naturalHeight===height;
 },canvas));
 assert.deepEqual(await page.locator('#adv .adv-actor').evaluateAll(nodes=>nodes.map(el=>el.getAttribute('data-camera'))),['normal','normal'])
 if(dynamic){
  const canvas=page.locator('#adv .adv-actor[data-actor=vanilla] canvas:not([hidden])')
  await canvas.waitFor({state:'visible'})
  const first=await canvas.elementHandle()
  assert(first)
  await page.emulateMedia({reducedMotion:'reduce'})
  const fallback=page.locator('#adv .adv-actor[data-actor=vanilla] img')
  await fallback.waitFor({state:'visible'})
  await page.locator('#adv [data-action=replay]').click()
  await until(c=>c.adv.dataset.page==='1-1'&&c.adv.dataset.complete==='true')
  assert(await fallback.evaluate(img=>{
   const box=img.getBoundingClientRect(),layer=img.parentElement!.getBoundingClientRect()
   return box.width>0&&Math.abs(box.left-layer.left)<1&&Math.abs(box.top-layer.top)<1
  }))
  await screenshot('mobile-static-fallback')
  await page.emulateMedia({reducedMotion:'no-preference'})
  await canvas.waitFor({state:'visible'})
  assert(await first.evaluate(node=>node===document.querySelector('#adv .adv-actor canvas:not([hidden])')))
  await page.keyboard.press('ArrowLeft')
  await until(c=>c.adv.dataset.page==='1-0'&&!document.querySelector('#adv .adv-actor'))
  await page.keyboard.press('ArrowRight')
  await until(c=>c.adv.dataset.page==='1-1'&&c.adv.dataset.complete==='true')
  assert(await first.evaluate(node=>node===document.querySelector('#adv .adv-actor canvas:not([hidden])')))
  await page.locator('#mode').click()
  await until(c=>!c.story.hidden)
  await web.evaluate(c=>c.button('mode').click())
  await canvas.waitFor({state:'visible'})
  assert(await first.evaluate(node=>node===document.querySelector('#adv .adv-actor canvas:not([hidden])')))
  await first.dispose()
  await checkModels(false)
 }
 page.off('request',trackModels)
 assert.equal(await page.evaluate(()=>fetch('/api/adv/actors/v1/unknown.png').then(r=>r.status)),404)
 for (const ext of ['psb','psb.gz','js']) {
  const statuses=await page.evaluate(async ext=>Promise.all(['unknown','azuki','vanilla'].map(async id=>{
   const response=await fetch('/api/adv/idle/v1/'+id+'.'+ext)
   await response.body?.cancel()
   return [response.status,response.headers.get('cache-control')]
  })),ext)
  assert.deepEqual(statuses,[[404,'no-store'],[dynamic?200:204,'no-store'],[dynamic?200:204,'no-store']])
 }
 const sprite=page.locator('#adv .adv-actor[data-actor=vanilla] canvas:not([hidden])')
 const sampleIdle=()=>sprite.evaluate((canvas:HTMLCanvasElement)=>{
  const copy=document.createElement('canvas')
  copy.width=96
  copy.height=144
  const ctx=copy.getContext('2d')!
  ctx.drawImage(canvas,0,0,copy.width,copy.height)
  const data=ctx.getImageData(0,0,copy.width,copy.height).data
  return Array.from(data.filter((_,index)=>index%4===3))
 })
 async function expectMotion(label:string){
  const first=await sampleIdle()
  assert(first.some(alpha=>alpha>128))
  await poll(async()=>(await sampleIdle()).some((alpha,i)=>alpha!==first[i]),label)
 }
 async function expectFrozen(label:string){
  const frozen=await sampleIdle()
  await page.evaluate(()=>new Promise<void>(resolve=>{
   const start=performance.now()
   let frames=0
   function tick(now:number){
    frames++
    if(frames>=6&&now-start>=200)resolve()
    else requestAnimationFrame(tick)
   }
   requestAnimationFrame(tick)
  }))
  assert.deepEqual(await sampleIdle(),frozen,label)
 }
 async function checkLift(view:string,action:'advance'|'replay'){
  const selector='#adv .adv-actor[data-actor=chocola] canvas:not([hidden])'
  await page.locator(selector).waitFor({state:'visible'})
  if(action==='advance'){
   await page.locator('#adv [data-action=back]').click()
   await until(c=>c.adv.dataset.page==='1-0'&&c.adv.dataset.complete==='true')
  }
  // Measure the top of the ink inside a stationary canvas. CSS translation
  // alone cannot pass this test, and a second outer hop must also fail.
  const trace=await page.evaluateHandle(({action,selector})=>{
   const adv=document.getElementById('adv')!
   adv.querySelector<HTMLElement>('[data-action='+action+']')!.click()
   const canvas=document.querySelector<HTMLCanvasElement>(selector)!
   const layer=canvas.parentElement!
   const copy=document.createElement('canvas')
   copy.width=320
   copy.height=480
   const ctx=copy.getContext('2d',{willReadFrequently:true})!
   ctx.globalCompositeOperation='copy'
   const top=()=>{
    ctx.drawImage(canvas,0,0,copy.width,copy.height)
    const data=ctx.getImageData(0,0,copy.width,copy.height).data
    for(let i=3;i<data.length;i+=4)if(data[i]>=128)return Math.floor(i/4/copy.width)
    throw Error('Empty actor')
   }
   const start=top()
   const sample={start,peak:start,last:start,translated:false,done:false}
   function tick(){
    sample.last=top()
    sample.peak=Math.min(sample.peak,sample.last)
    sample.translated ||= !!layer.style.translate
    sample.done=adv.dataset.complete==='true'
    if(!sample.done)requestAnimationFrame(tick)
   }
   requestAnimationFrame(tick)
   return sample
  },{action,selector})
  let result:{start:number,peak:number,last:number,translated:boolean,done:boolean}
  try{
   await poll(()=>trace.evaluate(s=>s.start-s.peak>=3||s.done),'model lift')
   await screenshot(view+'-'+action+'-lift')
   await poll(()=>trace.evaluate(s=>s.done),'model settled')
   result=await trace.jsonValue()
  }finally{
   await trace.dispose()
  }
  assert(!result.translated && result.start-result.peak>=3 && Math.abs(result.start-result.last)<=2,JSON.stringify(result))
  await screenshot(view+'-'+action+'-landed')
 }
 if(dynamic){
  await sprite.waitFor({state:'visible',timeout:15000})
  await expectMotion('idle motion')
  await screenshot('idle-vanilla')
  await page.locator('[data-speed]').selectOption('instant')
  await checkLift('mobile','advance')
  await checkLift('mobile','replay')
  await page.locator('#adv [data-action=replay]').click()
  await until(c=>c.adv.dataset.complete==='true')
  // Reading pauses when the text is hidden. Sample both sides of that
  // click synchronously, so idle and expression frames cannot intervene.
  await poll(()=>page.evaluate(()=>{
   const hide=document.querySelector<HTMLButtonElement>('#adv [data-action=hide]')!
   // Reading the production canvas directly may switch its rendering backend.
   const copy=document.createElement('canvas')
   const ctx=copy.getContext('2d',{willReadFrequently:true})!
   const sample=(actor:string)=>{
    const canvas=document.querySelector<HTMLCanvasElement>('#adv [data-actor='+actor+'] canvas')!
    copy.width=canvas.width
    copy.height=canvas.height
    ctx.drawImage(canvas,0,0)
    return ctx.getImageData(0,0,copy.width,copy.height).data
   }
   const speaker=sample('vanilla'), listener=sample('chocola')
   hide.click()
   const closed=sample('vanilla'), still=sample('chocola')
   hide.click()
   for(let i=0;i<listener.length;i++)if(listener[i]!==still[i])throw Error('Listener changed on speech pause')
   for(let i=0;i<speaker.length;i++)if(Math.abs(speaker[i]-closed[i])>32)return true
   return false
  }),'visible speaker motion after instant reveal')
  await expectMotion('resume after hiding dialogue')
  await screenshot('mobile-speech')
  await page.locator('[data-speed]').selectOption('fast')
  await page.locator('#reply').click()
  await expectMotion('idle while composing')
  await screenshot('mobile-idle-reply')
  await page.locator('#reply-history').click()
  await until(c=>c.dialog('adv-log').open)
  await expectFrozen('history pauses idle even over the composer')
  await page.locator('#adv-log [data-action=close]').click()
  await until(c=>document.activeElement===c.draft)
  await expectMotion('idle after returning to the composer')
  await page.locator('#adv [data-action=guide]').click()
  await until(c=>c.dialog('adv-guide').open)
  await expectFrozen('reading help pauses idle even over the composer')
  await page.locator('#adv-guide [data-action=close]').click()
  await until(c=>!c.dialog('adv-guide').open)
  await expectMotion('idle after closing reading help over the composer')
  await page.locator('#menu').click()
  await until(c=>c.panel.open&&!c.element('home').hidden)
  await expectFrozen('menu pauses idle even over the composer')
  await page.locator('#home [data-page=ideas]').click()
  await until(c=>!c.panel.open&&!!document.getElementById('stage-choices')&&!c.element('ideas').hidden)
  await expectMotion('idle resumes when switching from menu to suggestions')
  await page.locator('#stage-choices [data-action=return]').click()
  await until(c=>c.panel.open&&!c.element('home').hidden)
  await expectFrozen('returning to menu pauses idle again')
  await page.locator('#panel [data-action=close]').click()
  await until(c=>!c.panel.open)
  await expectMotion('idle resumes over the composer after closing menu')
  await page.locator('#resume').click()
 }
 const info=await page.evaluate(async()=>{
  const response=await fetch('/api/adv/actors/v1/vanilla.png')
  await response.body?.cancel()
  return [response.status,response.headers.get('cache-control')]
 })
 assert.deepEqual(info,[200,'no-store'])
 assert.equal(await page.evaluate(()=>fetch('/adv/actors/v1/vanilla.png').then(r=>r.status)),404)
 await background('shop-day');
 await desktop(1440,900);
 if(dynamic){
  await checkLift('desktop','advance')
  await checkLift('desktop','replay')
  const listener=page.locator('#adv .adv-actor[data-actor=chocola] canvas:not([hidden])')
  await listener.waitFor({state:'visible'})
  const sampleListener=()=>listener.evaluate((canvas:HTMLCanvasElement)=>{
   const copy=document.createElement('canvas')
   copy.width=96
   copy.height=144
   const ctx=copy.getContext('2d')!
   ctx.drawImage(canvas,0,0,copy.width,copy.height)
   return {
    text:document.querySelector('#adv .adv-line')?.textContent??'',
    pixels:Array.from(ctx.getImageData(0,0,copy.width,copy.height).data)
   }
  })
  await page.locator('[data-speed]').selectOption('slow')
  await page.locator('#adv [data-action=replay]').click()
  await until(()=>(document.querySelector('#adv .adv-line')?.textContent??'').includes('欢'))
  const speechStarted=performance.now()
  await until(()=>{
   const text=document.querySelector('#adv .adv-line')?.textContent??''
   return text.includes('欢迎回来')&&!text.includes('给巧克力的')
  })
  const before=await listener.boundingBox()
  assert(before)
  const beforeSample=await sampleListener()
  assert(beforeSample.text.includes('欢迎回来')&&!beforeSample.text.includes('给巧克力的'),beforeSample.text)
  assert(beforeSample.pixels.some((v,i)=>i%4===3&&v>128))
  await screenshot('expression-before')
  await page.locator('[data-speed]').selectOption('fast')
  await until(c=>c.adv.dataset.complete==='true'&&document.querySelector('#adv .adv-line')?.textContent?.endsWith('给巧克力的。')===true)
  assert.equal(await listener.isVisible(),true)
  assert.deepEqual(await listener.boundingBox(),before)
  const spokenLine='欢迎回来。先别包最小的那盒，里面的饼干是给巧克力的。'
  const spokenStart=spokenLine.indexOf('给巧克力的')
  const cueMs=phraseTime(speechPlan(spokenLine).spans,spokenStart,spokenStart+'给巧克力的'.length)??0
  const remaining=Math.ceil(cueMs+600-(performance.now()-speechStarted))
  if(remaining>0)await wait(remaining)
  await poll(async()=>{
   const {pixels}=await sampleListener()
   let changed=0
   for(let i=0;i<pixels.length;i+=4){
    if(Math.abs(pixels[i]-beforeSample.pixels[i])>16||
       Math.abs(pixels[i+1]-beforeSample.pixels[i+1])>16||
       Math.abs(pixels[i+2]-beforeSample.pixels[i+2])>16) changed++
   }
   return changed>=24
  },'expression pixel change')
  await screenshot('expression-after')
  // Interrupt the typewriter. Only the actor clock should continue.
  await page.locator('[data-speed]').selectOption('slow')
  await page.locator('#adv [data-action=replay]').click()
  await until(()=>!!document.querySelector('#adv .adv-line')?.textContent)
  await page.locator('#adv-ideas').click()
  const line=page.locator('#adv .adv-line')
  const pausedText=await line.textContent()
  assert.equal(await web.evaluate(c=>c.adv.dataset.complete),'false')
  await expectMotion('idle while editing the suggestion direction')
  await screenshot('desktop-idle-ideas')
  await page.getByRole('button',{name:'自由回复'}).click()
  await expectMotion('idle after switching from suggestions to a reply')
  await screenshot('desktop-idle-reply')
  assert.equal(await line.textContent(),pausedText)
  await page.locator('#resume').click()
  await page.locator('[data-speed]').selectOption('fast')
  await until(c=>c.adv.dataset.complete==='true')
 }
 await screenshot('desktop-shop');
 await touchViewport(568,320);
 await until(()=>innerWidth===568&&document.body.scrollWidth<=innerWidth);
 await screenshot('compact-shop');
 await touchViewport(568,265);
 await page.locator('#adv [data-action=replay]').click();
 await until(c=>c.adv.dataset.complete==='true'&&!!c.adv.querySelector('.adv-cue.has-more'));
 await screenshot('compact-overflow');
 await page.keyboard.press('ArrowRight');
 await until(c=>c.adv.querySelector('.adv-line')!.scrollTop>0);
 assert.equal(await web.evaluate(c=>c.adv.dataset.page),'1-1');
 await screenshot('compact-scrolled');
 await touchViewport(390,844);
 await until(()=>document.querySelector<HTMLElement>('.adv-rotate')!.offsetHeight>0);
 await screenshot('portrait');
 await touchViewport(844,390);
 await until(()=>document.querySelector<HTMLElement>('.adv-stage')!.offsetHeight>0);
 assert.equal(await web.evaluate(c=>c.adv.dataset.page),'1-1');
 await page.evaluate(()=>document.querySelector<HTMLButtonElement>('#adv [data-action=advance]')!.click());
 assert.equal(await web.evaluate(c=>c.state().then(state=>document.activeElement===c.draft&&state.session?.count===1)),true);
 assert.equal(await page.locator('#author').innerText(),'嘉祥');
 assert.ok(!(await page.locator('#composer').innerText()).includes('欢迎回来'));
 await web.evaluate(c=>{
  c.button('resume').click();
  c.openPage('settings');
  c.select('size','22');
 });
 assert.equal(await page.evaluate(()=>getComputedStyle(document.querySelector<HTMLElement>('#adv .adv-line')!).fontSize),'22px');
 await web.evaluate(c=>c.select('theme','dark'));
 const dark=await web.evaluate(c=>getComputedStyle(c.adv).backgroundColor);
 await web.evaluate(c=>c.select('theme','light'));
 assert.notEqual(dark,await web.evaluate(c=>getComputedStyle(c.adv).backgroundColor));
 await web.evaluate(c=>c.panel.close());
 await page.evaluate(()=>document.querySelector<HTMLButtonElement>('#adv [data-action=hide]')!.click());
 assert.equal(await web.evaluate(c=>c.adv.classList.contains('adv-hidden')),true);
 await page.evaluate(()=>document.querySelector<HTMLButtonElement>('#adv [data-action=advance]')!.click());
 assert.equal(await web.evaluate(c=>c.adv.classList.contains('adv-hidden')),false);
 await page.locator('#reply').click();
 await page.locator('#draft').fill(':options');
 await page.locator('#send').click();
 await until(c=>c.state().then(state=>state.active?.cancel===true&&!c.element('cancel').hidden&&state.active.phase!=='处理中'));
 assert.equal(await web.evaluate(c=>c.execute(':continue')),409);
 assert.equal(await web.evaluate(c=>c.draft.disabled&&c.draft.value===':options'),true);
 assert.equal(await page.locator('[data-pending-reply]').count(),0);
 await touchViewport(844,225);
 await until(c=>c.element('cancel').offsetHeight>0&&c.element('cancel').getBoundingClientRect().bottom<=innerHeight);
 await page.locator('#panel [data-action=close]').click();
 await until(c=>!c.panel.open);
 await web.evaluate(c=>c.openPage('saves'));
 await until(c=>c.panel.open&&!!document.querySelector<HTMLElement>('#saves [data-menu-status]'));
 // Keep six responses open through the real cancel and subsequent state read.
 // SSE gives deterministic overlap, independent of image size or LAN speed.
 await cdp.send('Network.enable');
 const streams=new Map<string,number>();
 const observed=(event:{response:{url:string,protocol?:string,connectionId:number}})=>{
  const {url,protocol,connectionId}=event.response;
  const {pathname,search}=new URL(url);
  if(protocol==='h2'&&(pathname==='/api/cancel'||pathname==='/api/state'||
      (pathname==='/api/events'&&search.startsWith('?stream='))))streams.set(pathname+search,connectionId);
 };
 cdp.on('Network.responseReceived',observed);
 const held=await page.evaluateHandle(async()=>{
  const controller=new AbortController();
  const signal=AbortSignal.any([controller.signal,AbortSignal.timeout(15000)]);
  const responses=await Promise.all(Array.from({length:6},async(_,i)=>{
   const response=await fetch('/api/events?stream='+i,{signal,cache:'no-store'});
   if(!response.ok||!response.headers.get('content-type')?.startsWith('text/event-stream'))throw Error('SSE unavailable');
   return response;
  }));
  return {controller,signal,responses};
 });
 try{
  await page.locator('#panel #cancel').click();
  await touchViewport(844,390);
  await until(c=>c.state().then(state=>state.last.status==='cancelled'&&!c.draft.disabled));
  assert.equal(await held.evaluate(({signal})=>signal.aborted),false);
  assert.equal(streams.size,8,'six HTTP/2 responses plus cancel and state');
  assert.equal(new Set(streams.values()).size,1,'all requests multiplexed on the same connection');
 }finally{
  cdp.off('Network.responseReceived',observed);
  await held.evaluate(({controller})=>controller.abort());
  await held.dispose();
 }
 await until(c=>!!document.querySelector<HTMLElement>('#list [aria-current=true]')&&!c.draft.disabled);
 assert.equal(await web.evaluate(c=>c.draft.value),':options');
 await page.locator('#panel [data-action=close]').click();
 await until(c=>!c.panel.open);
 await page.locator('#adv-ideas').click();
 await page.locator('#hint').fill('看看早晨的街道');
 await page.keyboard.press('Control+Enter');
 await until(c=>c.state().then(state=>state.active?.cancel===true&&!c.element('cancel').hidden&&state.active.phase!=='处理中'));
 automaticModels.length=0
 fixedRequests.length=0
 page.on('request',trackModels)
 await visit();
 await until(c=>c.state().then(state=>state.active?.cancel===true&&document.querySelector<HTMLTextAreaElement>('#draft')?.disabled===true));
 await checkModels(true)
 await poll(async()=>fixedRequests.length>=expectedImages.length,'mobile pack preload')
 assert.deepEqual([...fixedRequests].sort(),expectedImages)
 page.off('request',trackModels)
 assert.deepEqual(await page.evaluate(()=>({
  size:document.documentElement.style.getPropertyValue('--size'),
  theme:document.documentElement.style.colorScheme
 })),{size:'22px',theme:'light'});
 await until(c=>c.adv.dataset.ready==='yes'&&c.story.hidden);
 await web.evaluate(c=>c.element('cancel').click());
 await until(c=>c.state().then(state=>state.last.status==='cancelled'&&!state.active&&state.session?.count===1&&!c.draft.disabled));
 await until(c=>c.adv.dataset.page==='1-input-0'&&c.adv.dataset.complete==='true')
 assert(await page.locator('#adv .adv-bg:not(.adv-out)').evaluate(el=>el.getAttribute('src')?.startsWith('blob:')))
 await page.keyboard.press('ArrowRight')
 await until(c=>c.adv.dataset.page==='1-0'&&c.adv.dataset.complete==='true')
 // The next actor has been prepared offscreen. Require the dynamic layer
 // on the very first render, before any asynchronous work can finish.
 assert.equal(await page.evaluate(()=>{
  document.querySelector<HTMLButtonElement>('#adv [data-action=advance]')!.click()
  return !!document.querySelector('#adv .adv-actor canvas:not([hidden])')
 }),dynamic)
 await until(c=>c.adv.dataset.page==='1-1'&&c.adv.dataset.complete==='true')
 await background('shop-day')
 await until(()=>!!document.querySelector<HTMLImageElement>('#adv .adv-actor img, #adv img.adv-actor')?.naturalWidth)
 if(dynamic)await until(()=>document.querySelectorAll('#adv .adv-actor canvas:not([hidden])').length===2)
 await page.locator('#notice:not([hidden]) #dismiss').evaluateAll(buttons=>buttons.forEach(b=>(b as HTMLElement).click()))
 await screenshot('mobile-on-demand')
 await page.keyboard.press('ArrowLeft')
 await until(c=>c.adv.dataset.page==='1-0')
 await page.keyboard.press('ArrowLeft')
 await until(c=>c.adv.dataset.page==='1-input-0')
 // Return to a shot with both actors on stage for the choices checks.
 await page.keyboard.press('ArrowRight')
 await until(c=>c.adv.dataset.page==='1-0'&&c.adv.dataset.complete==='true')
 await page.keyboard.press('ArrowRight')
 await until(c=>c.adv.dataset.page==='1-1'&&c.adv.dataset.complete==='true')
 await page.locator('#reply').click();
 await page.locator('#draft').fill('这份草稿不能被覆盖');
 await page.locator('[data-run=":retry"]').click();
 assert.equal(await page.locator('#preview').textContent(),'看看早晨的街道');
 if(dynamic) await expectFrozen('confirm dialog pauses idle even over the composer');
 await page.locator('#accept').click();
 await until(c=>c.state().then(state=>state.session?.options?.length===1&&!state.active&&!c.draft.disabled));
 assert.equal(await web.evaluate(c=>!c.panel.open&&!!document.getElementById('stage-choices')&&!c.element('ideas').hidden),true);
 await until(()=>!!document.querySelector<HTMLElement>('#options button:not(:disabled)'));
 assert.equal(await page.locator('#options button').first().innerText(),'嘉祥：看看茶具。');
 if(dynamic){
  await expectMotion('idle with generated suggestions')
  await screenshot('mobile-idle-choices')
 }
 assert.equal(await page.locator('#options button:last-child svg').isVisible(),true);
 await page.getByRole('button',{name:'写方向'}).click();
 assert.equal(await page.locator('#hint').isVisible(),true);
 await page.locator('#hint').fill('先保留这个方向');
 await page.getByRole('button',{name:'看建议'}).click();
 assert.equal(await page.locator('#hint').isVisible(),false);
 const refresh=page.waitForRequest(req=>req.url().endsWith('/api/command'));
 await page.getByRole('button',{name:'换一组'}).click();
 const refreshBody:Pick<Command,'input'>=(await refresh).postDataJSON();
 assert.equal(refreshBody.input,':options');
 await until(c=>!c.draft.disabled&&!!document.querySelector<HTMLElement>('#options button:enabled'));
 assert.equal(await page.locator('#hint').inputValue(),'先保留这个方向');
 // Exercise an overflowing list without sending extra commands or changing the saved options.
 const headerTop=await web.evaluate(({element})=>{
  const options=element('options');
  for(let i=0;i<8;i++)options.append(options.firstElementChild!.cloneNode(true));
  return element('stage-choices').querySelector('header')!.getBoundingClientRect().top;
 });
 const scroller=page.locator('#stage-choices [data-scroll-area]');
 assert.equal(await scroller.evaluate(node=>node.scrollHeight>node.clientHeight&&node.scrollWidth===node.clientWidth),true);
 const touch=(type:'touchStart'|'touchMove'|'touchEnd',y?:number)=>cdp.send('Input.dispatchTouchEvent',{type,touchPoints:y?[{x:300,y}]:[]});
 const list=await scroller.boundingBox();
 assert(list);
 await touch('touchStart',list.y+list.height-10);
 for(const fraction of [.8,.65,.5,.35,.2])await touch('touchMove',list.y+fraction*list.height);
 await touch('touchEnd');
 await until(c=>c.element('stage-choices').querySelector('[data-scroll-area]')!.scrollTop>0);
 await scroller.evaluate(node=>{node.scrollTop=node.scrollHeight});
 assert.equal(await web.evaluate(({element},top)=>{
  const overlay=element('stage-choices');
  return overlay.scrollTop===0&&overlay.querySelector('header')!.getBoundingClientRect().top===top
   &&element('options').lastElementChild!.getBoundingClientRect().bottom<=overlay.querySelector('[data-scroll-area]')!.getBoundingClientRect().bottom+1;
 },headerTop),true);
 // Shrink the open list while the overflow arrow is visible. It must not
 // create scrollable space of its own or obscure the last short choice.
 await web.evaluate(c=>{
  c.element('stage-choices').querySelector<HTMLButtonElement>('[data-action=close]')!.click();
  c.openPage('settings');
  c.select('size','18');
  c.panel.close();
  c.openPage('ideas');
  document.getElementById('dismiss')?.click();
  const options=c.element('options');
  for(let i=0;i<8;i++)options.append(options.firstElementChild!.cloneNode(true));
 });
 await touchViewport(568,320);
 await until(c=>c.element('stage-choices').querySelector('[data-scroll-area]')!.hasAttribute('data-more'));
 await web.evaluate(({element})=>{
  const options=element('options');
  while(options.childElementCount>3)options.lastElementChild!.remove();
 });
 await until(({element})=>{
  const area=element('stage-choices').querySelector('[data-scroll-area]')!;
  return !area.hasAttribute('data-more')&&area.scrollHeight===area.clientHeight;
 });
 assert.equal(await web.evaluate(({element})=>{
   const rows=Array.from(element('options').children,el=>el.getBoundingClientRect());
   return rows[2].bottom<=element('stage-choices').querySelector('header')!.getBoundingClientRect().top
     &&rows[0].top>=document.querySelector('[data-choice-tip]')!.getBoundingClientRect().bottom
     &&rows[1].top>rows[0].bottom&&rows[2].top>rows[1].bottom;
 }),true);
 await touchViewport(844,390);
 await web.evaluate(c=>{
  c.element('stage-choices').querySelector<HTMLButtonElement>('[data-action=close]')!.click();
  c.openPage('settings');
  c.select('size','22');
  c.panel.close();
 });
 await until(c=>!c.panel.open&&!document.getElementById('stage-choices'));
 await web.evaluate(c=>c.openPage('ideas'));
 assert.equal(await scroller.evaluate(node=>node.scrollTop===0&&node.scrollHeight===node.clientHeight),true);
 await page.getByRole('button',{name:'编辑第 1 条建议'}).click();
 await page.locator('#append').waitFor();
 assert.equal(await page.locator('#draft').inputValue(),'这份草稿不能被覆盖');
 await page.locator('#append').click();
 await until(c=>c.draft.value.includes('看看茶具')&&!c.draft.disabled&&!c.panel.open&&!c.composer.hidden);
 assert.ok((await page.locator('#draft').inputValue()).startsWith('这份草稿不能被覆盖\n'));
 const keptDraft=await page.locator('#draft').inputValue();
 await page.locator('#composer [data-page=ideas]').click();
 await until(()=>!!document.querySelector<HTMLElement>('#options button:not(:disabled)'));
 if(dynamic){
  await expectMotion('idle with generated suggestions over the composer')
 }
 const requests:string[]=[];
 const trackForecast=(r:import('playwright-core').Request)=>{if(new URL(r.url()).pathname===forecast)requests.push(r.url())};
 page.on('request',trackForecast);
 await page.getByRole('button',{name:'嘉祥：看看茶具。'}).click();
 await until(c=>c.state().then(state=>state.session?.count===2&&!state.active&&!c.draft.disabled));
 assert.equal(await web.evaluate(c=>!c.panel.open&&c.composer.hidden&&c.adv.dataset.turn==='2'&&document.activeElement===c.adv),true);
 assert.equal(await page.locator('#draft').inputValue(),keptDraft);
 await until(c=>!!document.querySelector('#adv .adv-bg[data-private]:not([hidden])')&&c.adv.dataset.complete==='true');
 page.off('request',trackForecast);
 assert.deepEqual(requests,[]);
 const generated=await page.evaluate(()=>new URL(document.querySelector<HTMLImageElement>('#adv .adv-bg[data-private]')!.dataset.source!).pathname);
 assert.equal(generated,forecast);
 assert.match(generated,/^\/api\/adv\//);
 assert.equal(await page.evaluate(path=>fetch(path,{credentials:'omit'}).then(r=>r.status),generated),401);
 assert.equal(await page.evaluate(path=>caches.match(path).then(Boolean),generated),false);
 await screenshot('private-lane');
 await desktop(1440,900);
 await screenshot('desktop-lane');
 // Start in the middle of the history. Both surrounding scenes should
 // start loading before the first page change in either direction.
 await cdp.send('Network.clearBrowserCache');
 let publicImage: Route | undefined;
 const earlierImage=page.waitForRequest('**/adv/stairs-day.png');
 await page.route('**/adv/kitchen-day.png',route=>{publicImage=route},{times:1});
 const transitionReader=await page.evaluateHandle(async generated=>{
  const modulePath='/adv/replay.js';
  const reader:Replay=await import(modulePath);
  const root=document.createElement('div');
  root.id='transition';
  Object.assign(root.style,{position:'fixed',inset:'0',zIndex:'100'});
  document.body.append(root);
  const mounted=reader.mountReplay(root,{before:0,opening:null,openingTime:null,openingBackground:null,assets:{backgrounds:[],portraits:false},turns:[
   {turn:1,input:'',time:'2026-09-04T08:00:00+09:00',body:'[走下楼梯。]',backgrounds:['/adv/stairs-day.png'],transitions:[null]},
   {turn:2,input:'',time:'2026-09-04T08:01:00+09:00',body:'[店外的步道。]\n[推开门。]\n[走进厨房。]',backgrounds:[generated,generated,'/adv/kitchen-day.png'],transitions:['travel',null,'door']}
  ]},'换景',{turn:2,previous:false},{speed:'instant'});
  if(!mounted)throw Error('Missing transition reader');
  return mounted;
 },generated);
 await until(c=>!!c.element('transition').querySelector('.adv-bg[data-private]:not([hidden])'));
 assert.equal((await earlierImage).resourceType(),'image');
 await poll(async()=>!!publicImage,'preload the next background across same-scene pages');
 await until(c=>c.element('transition').dataset.complete==='true');
 assert.equal(await transitionReader.evaluate(reader=>{
  const root=document.getElementById('transition')!;
  const lane=root.querySelector('.adv-bg[data-private]');
  reader.advance();
  const reused=lane===root.querySelector('.adv-bg[data-private]');
  reader.advance();
  return reused&&!root.querySelector('.adv-out,[data-private]');
 }),true);
 await until(c=>c.element('transition').querySelector<HTMLImageElement>('.adv-bg[hidden]')!=null);
 assert.equal(await web.evaluate(c=>c.element('transition').querySelector<HTMLElement>('.adv-out,[data-private]')===null),true);
 await until(c=>c.element('transition').dataset.complete==='true');
 const kitchenLine=await page.locator('#transition .adv-line').evaluateHandle(line=>line.firstChild!);
 await screenshot('desktop-transition');
 assert(publicImage);
 assert.equal(publicImage.request().resourceType(),'image');
 await publicImage.continue();
 await until(c=>!!c.element('transition').querySelector('.adv-bg:not([hidden])'));
 assert(await kitchenLine.evaluate(node=>node===document.querySelector('#transition .adv-line')!.firstChild));
 await kitchenLine.dispose();
 assert.equal(await web.evaluate(c=>c.element('transition').dataset.complete),'true');
 await screenshot('desktop-kitchen');
 await transitionReader.evaluate(reader=>reader.back());
 await until(c=>!!c.element('transition').querySelector('.adv-bg[data-private]:not([hidden])'));
 await transitionReader.evaluate(reader=>{reader.back();reader.back()});
 await until(c=>!!c.element('transition').querySelector('.adv-bg[src$="/adv/stairs-day.png"]:not([hidden])'));
 assert.equal(await web.evaluate(c=>c.element('transition').dataset.turn),'1');
 await screenshot('desktop-back');
 await transitionReader.evaluate(reader=>{
  reader.destroy();
  document.getElementById('transition')!.remove();
 });
 await transitionReader.dispose();
 // Verify mountAdv's suspension levels independently of local E-mote assets.
 const suspensionStates=await page.evaluate(async()=>{
  const previousFocus=document.activeElement;
  const modulePath='/adv/replay.js';
  const reader:Replay=await import(modulePath);
  const root=document.createElement('div');
  root.id='suspend-check';
  Object.assign(root.style,{position:'fixed',inset:'0',zIndex:'100'});
  document.body.append(root);
  let checkIdlePaused:(()=>boolean)|undefined;
  let wakes=0;
  const fakeIdle={
   preload(){},
   destroy(){},
   attach(_art:HTMLElement,paused:()=>boolean=()=>false){
    checkIdlePaused=paused;
    return {actor(_id:string,img:HTMLImageElement){return img},expression(){},mouth(){return false},silence(){},
     startLift(){return false},stopLift(){},lifting(){return false},
     pose(){},canPresent(){return false},prepare(){},sync(){},prune(){},wake(){wakes++},destroy(){}};
   }
  };
  const mounted=reader.mountReplay(root,{before:0,opening:null,openingTime:null,openingBackground:null,assets:{backgrounds:[],portraits:false},turns:[
   {turn:1,input:'',time:'2026-09-04T08:00:00+09:00',body:'[门铃响了，店里热闹了起来。]',backgrounds:null,transitions:null}
  ]},'暂停校验',{turn:1,previous:false},{speed:'slow',idleSession:fakeIdle});
  if(!mounted||!checkIdlePaused)throw Error('Missing suspend-check reader');
  try{
   const states:[string,boolean,number][]=[];
   const record=(name:string)=>states.push([name,checkIdlePaused!(),wakes]);
   const closeDialog=(selector:string)=>new Promise<void>(resolve=>{
    const dialog=root.querySelector<HTMLDialogElement>(selector)!;
    dialog.addEventListener('close',()=>resolve(),{once:true});
    dialog.close();
   });
   record('initial');
   mounted.suspend('reading');
   record('reading');
   mounted.history();
   record('log-over-reading');
   await closeDialog('#adv-log');
   record('after-log');
   root.querySelector<HTMLButtonElement>('[data-action=guide]')!.click();
   record('guide-over-reading');
   await closeDialog('#adv-guide');
   record('after-guide');
   mounted.suspend('all');
   record('all');
   mounted.suspend('reading');
   record('back-to-reading');
   mounted.suspend(null);
   root.querySelector<HTMLButtonElement>('[data-action=hide]')!.click();
   record('hidden');
   return {states,complete:root.dataset.complete,hidden:root.classList.contains('adv-hidden')};
  }finally{
   mounted.destroy();
   root.remove();
   if(previousFocus instanceof HTMLElement)previousFocus.focus({preventScroll:true});
  }
 });
 assert.deepEqual(
  suspensionStates.states.map(([name,paused])=>[name,paused]),
  [
   ['initial',false],['reading',false],['log-over-reading',true],['after-log',false],
   ['guide-over-reading',true],['after-guide',false],['all',true],['back-to-reading',false],['hidden',false]
  ]
 );
 assert.equal(suspensionStates.complete,'false');
 assert.equal(suspensionStates.hidden,true);
 for(let i=1;i<suspensionStates.states.length;i++){
  assert(suspensionStates.states[i][2]>suspensionStates.states[i-1][2],suspensionStates.states[i][0]);
 }
 await checkStagedChoreography(page,until,desktop,touchViewport,errors,screenshot);
 await touchViewport(844,390);
 const arrivals:string[]=[];
 const trackArrival=(r:import('playwright-core').Request)=>{
  const path=new URL(r.url()).pathname;
  if(/^\/api\/adv\/[a-f0-9-]+$/.test(path)&&path!==forecast)arrivals.push(path);
 };
 page.on('request',trackArrival);
 const testReq=await web.evaluate(c=>c.command(':continue'));
 assert.equal(await web.evaluate(async(c,command)=>(await c.send(command)).status,testReq),202);
 assert.equal(await web.evaluate(async(c,command)=>{
  const response=await c.send(command);
  if(!response.ok)throw Error('Duplicate submission rejected');
  const result:{duplicate:boolean}=await response.json();
  return result.duplicate;
 },testReq),true);
 await until(c=>c.state().then(state=>state.session?.count===3&&!state.active&&!c.draft.disabled));
 // The image worker is gated. No GET should start on append, return or reload.
 // A reload can return before the lazy reader has mounted.
 const waitingPage=()=>until(()=>!!document.querySelector('#adv[data-page="3-0"][data-complete=true]')&&
  !!document.querySelector('#adv .adv-bg[data-private][hidden]:not([src]):not([data-failed])'));
 await waitingPage();
 const hint=()=>page.locator('#adv .adv-art').evaluate(el=>getComputedStyle(el,'::after').content);
 assert.ok((await hint()).includes('等待背景'));
 assert.equal(await page.locator('#adv .adv-bg.adv-out').count(),0);
 await screenshot('mobile-wait');
 await page.keyboard.press('ArrowRight');
 await until(c=>c.adv.dataset.page==='3-1');
 await page.keyboard.press('ArrowLeft');
 await waitingPage();
 await desktop(1440,900);
 await visit();
 await waitingPage();
 await screenshot('desktop-wait');
 await touchViewport(844,390);
 await visit();
 await waitingPage();
 await page.locator('#adv [data-action=replay]').click();
 await waitingPage();
 const line=await page.evaluateHandle(()=>document.querySelector('#adv .adv-line')!.firstChild!);
 const late=await page.evaluate(()=>new URL(document.querySelector<HTMLImageElement>('#adv .adv-bg[data-private]')!.dataset.source!).pathname);
 assert.notEqual(late,forecast);
 const waiting=await web.evaluate(c=>c.state());
 assert.deepEqual(waiting.pendingBackgrounds,[late]);
 assert.deepEqual(arrivals,[]);
 await writeFile(join(imageGates,'arrival'),'ready');
 await until(c=>c.adv.dataset.page==='3-0'&&!!document.querySelector('#adv .adv-bg[data-private]:not([hidden])'));
 page.off('request',trackArrival);
 assert.deepEqual(arrivals,[late]);
 assert.deepEqual(await web.evaluate(async c=>(await c.state()).pendingBackgrounds),[]);
 assert(await line.evaluate(node=>node===document.querySelector('#adv .adv-line')!.firstChild));
 await line.dispose();
 assert.equal(await web.evaluate(async c=>(await c.state()).version),waiting.version);
 await screenshot('mobile-recovered');
 await desktop(1440,900);
 await screenshot('desktop-recovered');
 // Walk from the recovered private background into the shop. Sample the
 // actual paired reader, including its optional live actor canvases.
 for(const [label,resize,width,height] of [
  ['desktop',desktop,1440,810],
  ['tablet',touchViewport,1024,768],
  ['mobile',touchViewport,568,320]
 ] as const){
  await resize(width,height);
  await until(c=>c.adv.dataset.page==='3-0'&&c.adv.dataset.complete==='true'&&
    !!c.adv.querySelector('.adv-bg[data-private]:not([hidden])'));
  if(dynamic)await until(c=>c.adv.querySelectorAll('.adv-actor canvas:not([hidden])').length===2);
  const retained=await page.evaluateHandle(()=>{
   const root=document.getElementById('adv')!;
   return [...root.querySelectorAll('.adv-actor canvas:not([hidden]),img.adv-actor')];
  });
  try{
   assert(await web.evaluate(c=>{
    c.adv.querySelector<HTMLButtonElement>('[data-action=advance]')!.click();
    return c.adv.dataset.page==='3-1'&&!c.adv.querySelector('.adv-out,.adv-bg[data-private]');
   }));
   await until(c=>{
    const art=c.adv.querySelector('.adv-art')!;
    const black=Number(getComputedStyle(art,'::before').opacity);
    const target=art.querySelector<HTMLElement>('.adv-bg:not([hidden])');
    return black>0.05&&black<1&&target?.style.opacity==='1';
   });
   await screenshot('door-'+label);
   await until(c=>c.adv.dataset.complete==='true');
   await background('shop-day');
   assert(await retained.evaluate(nodes=>nodes.length===2&&nodes.every(node=>node.isConnected)));
   assert.equal(await page.locator('#adv .adv-art').evaluate(el=>getComputedStyle(el,'::before').opacity),'0');
   await screenshot('door-landed-'+label);
  }finally{
   await retained.dispose();
  }
  await page.locator('#adv [data-action=back]').click();
 }
 await touchViewport(844,390);
 assert.equal(await web.evaluate(async(c,command)=>(await c.send({...command,id:crypto.randomUUID()})).status,testReq),409);
 assert.equal(await web.evaluate(c=>c.execute(':quit')),403);
 assert.ok((await web.evaluate(c=>c.exported())).includes('Turns: 3'));
 await visit();
 await until(c=>c.state().then(state=>state.session?.count===3&&document.getElementById('pages')?.textContent.includes('早安')===true));
 await web.evaluate(c=>c.openPage('debug'));
 await until(c=>c.element('summary').textContent.length>8);
 await page.getByRole('button',{name:'ADV 演出',exact:true}).click();
 await until(c=>c.element('summary').textContent.includes('起图 shop-day')&&c.element('summary').textContent.includes('立绘入镜')&&c.element('summary').textContent.includes('漫画眼 2 次'));
 await web.evaluate(c=>c.element('summary').scrollIntoView({block:'end'}));
 await screenshot('mobile-debug');
 await page.locator('#debug-more > summary').click();
 await page.getByRole('button',{name:'演出原文',exact:true}).click();
 await until(c=>c.element('raw').textContent.includes('shop-day')&&c.element('raw').textContent.includes('vanilla')&&!c.element('details').hidden);
 const finalActors = await web.evaluate(c=>JSON.parse(c.element('raw').textContent).track.direction.frames.at(-1).actors)
 assert.equal(finalActors[0].expression.initial,'closed_smile')
 assert.equal(finalActors[0].expression.initial_eye,null)
 assert.equal(finalActors[1].expression.initial_eye,'circle_eyes')
 assert.deepEqual(finalActors[1].expression.after,[
  {phrase:'欢迎回来',target:'smile',eye:null},
  {phrase:'给巧克力的',target:'surprise',eye:'circle_eyes'}
 ])
 await until(c=>!c.draft.disabled);
 const original=await web.evaluate(async c=>(await c.state()).session!.id);
 await poll(()=>page.evaluate(count=>performance.getEntriesByType('resource').filter(r=>r.name.includes('/api/adv/actors/')||/\/adv\/[^/]+\.png$/.test(r.name)).length>=count,expectedImages.length))
 fixedRequests.length=0
 automaticModels.length=0
 page.on('request',trackModels)
 await web.evaluate(c=>{
  c.panel.close();
  c.button('reply').click();
  c.typeDraft('原存档草稿');
  c.openPage('saves');
 });
 await until(c=>!!document.querySelector<HTMLElement>('#list button[aria-current=true]')&&!c.button('fork').disabled);
 await page.locator('[data-save-page=fork]').click();
 await page.locator('#turn').fill('');
 await page.locator('#fork').click();
 assert.equal(await page.locator('#turn').getAttribute('aria-invalid'),'true');
 await page.locator('#turn').fill('01');
 await web.evaluate(c=>{c.failHistory();c.button('fork').click()});
 await until(c=>!c.connected()&&!c.panel.open&&c.element('notice').textContent.includes('连接中断'));
 assert.equal(await web.evaluate(c=>c.element('subtitle').textContent.endsWith('第 3 回合')&&c.draft.value==='原存档草稿'&&c.adv.dataset.turn==='3'),true);
 await web.evaluate(c=>c.reconnect());
 await until(c=>c.connected()&&c.element('subtitle').textContent.endsWith('第 1 回合')&&!c.draft.disabled);
 // The branch starts at turn one, but the opening keeps the root scene's clock.
 assert.equal(await web.evaluate(async c=>(await c.firstTurn()).openingTime),'2026-09-04T08:00:00+09:00');
 assert.equal(await page.evaluate(path=>fetch(path).then(r=>r.status),generated),200);
 assert.equal(await page.evaluate(path=>fetch(path).then(r=>r.status),late),404);
 assert.deepEqual(await web.evaluate(async c=>(await c.state()).readyBackgrounds),[{src:forecast,predicted:true}]);
 assert.equal(await web.evaluate(c=>c.draft.value),'');
 await web.evaluate(c=>{c.button('reply').click();c.typeDraft('分叉草稿');c.openPage('player')});
 await page.locator('#character').fill('香草');
 await page.locator('#switch').click();
 await until(c=>c.element('identity').textContent?.trim()==='香草'&&!c.panel.open&&!c.draft.disabled);
 await web.evaluate(c=>c.openPage('saves'));
 await until(()=>!!document.querySelector<HTMLElement>('#list button:not(:disabled)'));
 await page.evaluate(suffix=>Array.from(document.querySelectorAll<HTMLElement>('#list > *')).find(b=>b.textContent?.endsWith(suffix))!.click(),original.slice(-8));
 await until(c=>c.adv.dataset.turn==='3'&&c.story.hidden&&!c.draft.disabled);
 assert.equal(await web.evaluate(c=>c.state().then(s=>s.session?.id)),original);
 assert.equal(await web.evaluate(c=>c.draft.value),'原存档草稿');
 page.off('request',trackModels)
 assert.deepEqual(fixedRequests,[])
 assert.deepEqual(automaticModels.filter(path=>!path.endsWith('.js')),[])
 // Publish a direct choice over SSE while its acceptance reply is still
 // pending, then drop the reply. The choices must not pause the new turn.
 await page.locator('#adv-ideas').click();
 await page.locator('#suggest').click();
 await page.locator('#options button:enabled').first().waitFor();
 const choice=Promise.withResolvers<Route>();
 await page.route('**/api/command',route=>choice.resolve(route),{times:1});
 await page.locator('#options button').first().click();
 const choiceRoute=await choice.promise;
 assert.equal(await web.evaluate(c=>!c.panel.open&&!document.getElementById('stage-choices')&&c.composer.hidden&&c.draft.disabled&&document.activeElement===c.adv),true);
 assert.equal((await choiceRoute.fetch()).status(),202);
 await until(c=>c.adv.dataset.page==='4-input-0'&&c.draft.disabled);
 await choiceRoute.abort('failed');
 await until(c=>!c.draft.disabled&&!c.panel.open&&c.adv.dataset.page==='4-input-0');
 assert.equal(await page.locator('#draft').inputValue(),'原存档草稿');
 for(let count=5;count<=16;count++){
  await web.evaluate(c=>{c.button('reply').click();document.querySelector<HTMLButtonElement>('[data-run=":continue"]')!.click()});
  await poll(()=>web.evaluate((c,turn)=>c.adv.dataset.turn===String(turn)&&!c.draft.disabled,count));
 }
 await visit();
 await until(c=>c.state().then(state=>state.session?.count===16&&!!document.getElementById('pages')&&!c.pages.textContent.includes('早安')));
 await until(c=>c.adv.dataset.turn==='16'&&!c.button('adv-earlier').disabled);
 await background('shop-day');
 await touchViewport(320,235);
 assert.equal(await clock.innerText(),'08:16');
 assert.equal(await page.locator('.adv-title').evaluate(el=>el.scrollWidth<=el.clientWidth),true);
 await screenshot('compact-clock');
 assert.equal(await page.evaluate(()=>caches.match('/adv/shop-day.png').then(Boolean)),false);
 await desktop(1440,900);
 const log=()=>page.evaluate(()=>document.querySelector<HTMLButtonElement>('#adv [data-action=history]')!.click());
 await log();
 assert.equal(await web.evaluate(c=>c.button('adv-earlier').closest('dialog')!.open),true);
 const atEnd=await page.locator('#adv dialog[open] [data-scroll-area]').evaluate(body=>({
  bottom:body.scrollTop>0&&body.scrollTop+body.clientHeight>=body.scrollHeight-1,
  offset:body.scrollTop
 }));
 assert.ok(atEnd.bottom);
 await page.mouse.move(720,450);
 await page.mouse.wheel(0,-180);
 await poll(()=>page.evaluate(offset=>document.querySelector('#adv dialog[open] [data-scroll-area]')!.scrollTop<offset,atEnd.offset));
 const counter=await page.locator('.adv-title').innerText();
 await page.locator('#adv-earlier').click();
 await until(c=>c.button('adv-earlier').disabled&&c.dialog('adv-log').open&&c.dialog('adv-log').textContent.includes('早安'));
 assert.equal(await clock.innerText(),'9 月 4 日 08:16');
 assert.equal(await page.locator('#adv-log h3 time').first().innerText(),'9 月 4 日 08:00');
 assert.equal(await page.locator('#adv-log h3 time').last().innerText(),'9 月 4 日 08:16');
 assert.equal(await page.locator('.adv-title').innerText(),counter);
 assert.equal(await web.evaluate(c=>c.adv.dataset.turn),'16');
 await web.evaluate(c=>c.button('adv-latest').click());
 await log();
 assert.equal(await page.evaluate(()=>document.querySelector<HTMLElement>('#adv dialog[open]')!.textContent.split('嘉祥：早安').length),2);
 await page.evaluate(()=>document.querySelector<HTMLButtonElement>('#adv [data-page-index]')!.click());
 await until(c=>c.adv.dataset.turn==='0');
 assert.equal(await clock.innerText(),'9 月 4 日 08:00');
 await page.locator('#adv [data-action=history]').click();
 await page.locator('#adv [data-action=fork]').click();
 await until(c=>c.panel.open&&!c.element('branch').hidden&&!c.button('fork').disabled);
 assert.equal(await page.locator('#turn').inputValue(),'0');
 await page.locator('#panel [data-action=close]').click();
 await until(c=>!c.panel.open);
 await page.locator('#adv-ideas').click();
 await page.locator('#suggest').click();
 await page.locator('#options button:enabled').first().waitFor();
 assert.ok((await page.locator('#ideas [data-choice-review]').innerText()).includes('第 16 回合'));
 await page.locator('#options button').first().click();
 assert.ok((await page.locator('#confirm-text').innerText()).includes('第 16 回合'));
 await page.locator('#confirm [data-variant=quiet]').click();
 await page.getByRole('button',{name:'自由回复'}).click();
 await until(c=>!c.panel.open&&!document.getElementById('stage-choices')&&document.activeElement===c.draft);
 assert.equal(await page.locator('#reviewing').isVisible(),true);
 assert.deepEqual(await page.locator('#composer').boundingBox(),await page.locator('.adv-box').boundingBox());
 await page.locator('#draft').fill(':help');
 await page.locator('#send').click();
 await page.locator('#result [data-command-group]').first().waitFor();
 assert.equal(await page.locator('#confirm').count(),0);
 assert.ok((await page.locator('#result dt').allTextContents()).includes(':continue'));
 assert.ok(!(await page.locator('#result').innerText()).includes(':quit'));
 await screenshot('desktop-help');
 await page.locator('#panel [data-action=close]').click();
 await until(c=>!c.panel.open);
 await page.locator('#draft').fill('只预览，不要提交');
 await page.locator('#send').click();
 await page.locator('#confirm [data-variant=quiet]').click();
 assert.equal(await page.locator('#draft').inputValue(),'只预览，不要提交');
 assert.equal(await web.evaluate(c=>c.state().then(s=>s.session?.count)),16);
 await page.locator('[data-run=":continue"]').click();
 assert.ok((await page.locator('#confirm-text').innerText()).includes('第 16 回合'));
 await page.locator('#confirm [data-variant=quiet]').click();
 await page.locator('#resume').click();
 await log();
 assert.equal(await web.evaluate(c=>c.dialog('adv-log').textContent.includes('早安')),true);
 await web.evaluate(c=>c.button('adv-latest').click());
 await until(c=>c.adv.dataset.turn==='16');
 assert.equal(await clock.innerText(),'9 月 4 日 08:16');
 assert.equal(await page.evaluate(()=>document.body.scrollWidth<=innerWidth),true);
 await web.evaluate(c=>c.button('mode').click());
 await touchViewport(390,844);
 automaticModels.length=0;
 page.on('request',trackModels);
 await visit();
 await until(c=>c.state().then(state=>state.session?.count===16&&!!document.getElementById('pages')&&!c.pages.textContent.includes('早安')&&c.element('subtitle').textContent.endsWith('第 16 回合')&&!c.story.hidden));
 assert.equal(automaticModels.length,0);
 page.off('request',trackModels);
 await page.context().setOffline(true);
 await until(c=>!c.connected());
 await web.evaluate(c=>{c.story.scrollTop=0});
 await until(c=>c.story.scrollTop===0&&!!document.getElementById('story-latest'));
 assert.equal(await page.locator('#reviewing').count(),0);
 await page.context().setOffline(false);
 await until(c=>c.pages.textContent.includes('早安')&&c.story.scrollTop>0);
 assert.equal(await page.evaluate(()=>document.body.scrollWidth<=innerWidth),true);
 await page.context().setOffline(true);
 await until(c=>!c.connected());
 await page.context().setOffline(false);
 await until(c=>c.state().then(state=>c.connected()&&state.session?.count===16));
 assert.equal(await page.evaluate(()=>document.querySelector<HTMLLinkElement>('link[rel=manifest]')!.href.endsWith('/manifest.webmanifest')),true);
 await page.evaluate(()=>navigator.serviceWorker.ready.then(()=>true));
 assert.equal(await page.evaluate(()=>caches.keys().then(async keys=>(await (await caches.open(keys[0])).keys()).some(r=>r.url.includes('/api/')))),false);
 assert.equal(await page.evaluate(()=>caches.match('/adv/replay.js').then(Boolean)),true);
 assert.equal(await page.evaluate(()=>caches.match('/ui.css').then(Boolean)),true);
 await touchViewport(844,390);
 await web.evaluate(c=>c.button('mode').click());
 await until(c=>c.adv.dataset.ready==='yes');
 await web.evaluate(c=>c.openPage('saves'));
 await until(()=>!!document.querySelector<HTMLElement>('#scenes button:not(:disabled)'));
 await page.locator('[data-save-page=new]').click();
 await web.evaluate(c=>c.element('scenes').querySelector<HTMLButtonElement>(':scope > :last-child')!.click());
 await until(c=>c.state().then(state=>state.session?.count===0&&!c.element('adv-empty').hidden&&!c.draft.disabled));
 assert.equal(await web.evaluate(c=>c.adv.childElementCount===0&&c.story.hidden),true);
 await page.evaluate(()=>document.querySelector<HTMLButtonElement>('[data-run=":continue"]')!.click());
 await until(c=>c.state().then(state=>state.session?.count===1&&c.adv.dataset.turn==='1'&&!c.draft.disabled));
 await page.locator('#mode').click();
 await touchViewport(390,844);
 await checkSubmissionAndTarget(page,web,until,desktop);
 await web.evaluate(c=>{c.openPage('settings');c.button('logout').click()});
 await page.locator('#confirm [data-variant=quiet]').click();
 assert.equal(await web.evaluate(c=>c.connected()&&c.panel.open&&!c.element('settings').hidden),true);
 await page.locator('#logout').click();
 await page.locator('#accept').click();
 await until(c=>!c.connected()&&!c.draft.value&&!c.adv.childElementCount);
 assert.equal(await web.evaluate(c=>c.adv.childElementCount===0&&!c.draft.value),true);
 assert.equal(await page.evaluate(()=>fetch('/api/state').then(r=>r.status)),401);
 assert.equal(await page.evaluate(path=>fetch(path).then(r=>r.status),forecast),401);

 await until(()=>document.querySelector<HTMLElement>('#pages .intro')?.textContent?.includes('配对链接')===true);
 assert.equal(await web.evaluate(c=>c.element('notice').hidden&&c.composer.hidden),true);
 await desktop(1440,900);
 assert.equal(await page.evaluate(()=>document.body.scrollWidth<=innerWidth),true);
 // Preference storage can be refused even when the static UI loads normally.
 await page.addInitScript(()=>{
  Object.defineProperty(window,'localStorage',{get(){throw new DOMException('Storage blocked','SecurityError')}});
 });
 await visit();
 await until(()=>document.querySelector<HTMLElement>('#pages .intro')?.textContent?.includes('配对链接')===true);
 await web.evaluate(c=>c.openPage('settings'));
 assert.ok((await page.locator('#settings').innerText()).includes('仅在当前页面生效'));
 await page.locator('#size').selectOption('20');
 assert.equal(await web.evaluate(c=>getComputedStyle(c.pages).fontSize),'20px');
 await page.locator('#panel [data-action=close]').click();

 // The independent preview must render the same controls without the Web service.
 const tour=await preview({scene:'la-soleil-sunday'});
 try {
  await visit(tour.url);
  await until(()=>(document.querySelector<HTMLImageElement>('#adv .adv-bg')?.naturalWidth??0)>0);
  assert.equal(await page.evaluate(()=>new URL(document.querySelector<HTMLImageElement>('.adv-bg')!.src).pathname),'/assets/living-dawn.png');
  assert.equal(await clock.count(),0);
  await page.evaluate(()=>document.querySelector<HTMLButtonElement>('[data-action=advance]')!.click());
  await until(c=>c.adv.dataset.complete==='true');
  await page.evaluate(()=>document.querySelector<HTMLButtonElement>('[data-action=advance]')!.click());
  await until(c=>c.adv.dataset.index==='1');
  await page.keyboard.press('ArrowLeft');
  assert.equal(await web.evaluate(c=>c.adv.dataset.index==='0'&&c.adv.dataset.complete==='true'),true);
  assert.equal(await page.evaluate(()=>navigator.serviceWorker.getRegistrations().then(r=>r.length)),0);
  assert.deepEqual(errors.pageErrors,[]);
 } finally {
  tour.server.close();
 }
 await web.dispose();
 await checkWorkspaceChange(page,url);
}

async function checkSubmissionAndTarget(page: Page,web:Web,until: WaitForState,desktop: BrowserSession['setViewport']) {
 // Commit on the host, then lose just the acceptance response. Even if the SSE
 // notification arrives first, the matching draft must be reconciled exactly once.
 let accepted:number|undefined;
 await page.route('**/api/command',async route=>{
  const response=await route.fetch();
  accepted=response.status();
  await route.abort('failed');
 },{times:1});
 await page.locator('#draft').fill('这条消息只发送一次。');
 await page.locator('#send').click();
 await until(c=>c.state().then(s=>s.session?.count===2&&!s.active&&!c.draft.disabled&&c.draft.value===''));
 assert.equal(accepted,202);
 assert.equal(await web.evaluate(c=>c.pages.textContent.split('这条消息只发送一次。').length),2);
 assert.equal(await page.locator('#send').isDisabled(),true);
 await desktop(1440,900);
 await checkReadingTargets(page,web,until);
 // The same paired browser can have multiple tabs. A stale dialog must never
 // change the role on a newly selected save.
 await web.evaluate(c=>c.openPage('ideas'));
 await page.locator('#hint').fill('旧存档方向');
 await page.locator('#panel [data-action=close]').click();
 await until(c=>!c.panel.open);
 await web.evaluate(c=>c.openPage('player'));
 await page.locator('#character').fill('仅供旧存档使用');
 const [other]=await Promise.all([page.waitForEvent('popup'),page.evaluate(()=>{window.open('/','_blank')})]);
 try {
  await other.locator('#composer [data-page=saves]').click();
  await other.locator('[data-save-page=new]').click();
  await other.locator('#scenes button').last().click();
  await page.bringToFront();
  await until(c=>!c.panel.open&&c.element('subtitle').textContent.endsWith('第 0 回合')&&!c.draft.disabled);
  await web.evaluate(c=>c.openPage('player'));
  assert.equal(await page.locator('#character').inputValue(),'');
  assert.equal(await page.locator('#switch').isDisabled(),true);
  await page.locator('#panel [data-action=close]').click();
  await until(c=>!c.panel.open);
  await web.evaluate(c=>c.openPage('ideas'));
  assert.equal(await page.locator('#hint').inputValue(),'');
  await page.locator('#panel [data-action=close]').click();
  await until(c=>!c.panel.open);
 } finally { await other.close() }
}

async function checkReadingTargets(page: Page,web:Web,until: WaitForState) {
 const button=(selector:string)=>page.locator(selector);
 const close=async()=>{
  await button('#panel [data-action=close]').click();
  await until(c=>!c.panel.open);
 };
 const warnsOnLeave=()=>page.evaluate(()=>{
  const e=new Event('beforeunload',{cancelable:true});
  window.dispatchEvent(e);
  return e.defaultPrevented;
 });
 await button('#draft').fill('[走到门口看看]');
 await button('#send').click();
 await until(c=>!!document.getElementById('turn-3')&&!c.draft.disabled&&c.draft.value==='');
 assert.equal(await button('#turn-3 .player-action').textContent(),'走到门口看看');
 assert.ok((await web.evaluate(c=>c.exported())).includes('[走到门口看看]'));
 // A text scroll changes only the viewport. It never selects a fork target.
 const footer=await button('#composer').boundingBox();
 await web.evaluate(c=>{c.story.scrollTop=Math.max(0,c.story.scrollTop-30)});
 await page.evaluate(()=>new Promise<void>(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done()))));
 assert(footer);
 assert.equal((await button('#composer').boundingBox())?.height,footer.height);
 assert.equal(await button('#reviewing').count(),0);
 await button('#composer [data-page=saves]').click();
 assert.equal(await button('#panel').getAttribute('data-theme'),'text');
 await button('[data-save-page=fork]').click();
 assert.equal(await button('#turn').inputValue(),'3');
 await close();
 await button('#turn-1 .story-fork').click();
 assert.equal(await button('#turn').inputValue(),'1');
 await close();
 await button('#mode').click();
 await until(c=>c.adv.dataset.page==='3-input-0'&&c.adv.dataset.complete==='true');
 assert.equal(await button('#adv .adv-line').textContent(),'走到门口看看');
 await button('[data-action=history]').click();
 assert.equal(await button('#adv-log [data-kind=action]').textContent(),'你的动作走到门口看看');
 await button('#adv-log [data-page-index="0"]').click();
 await button('#reply').click();
 await button('#draft').fill('接续最新');
 await button('#send').click();
 await button('#confirm #accept').click();
 await until(c=>!!document.getElementById('turn-4')&&!c.draft.disabled&&c.draft.value==='');
 assert.equal(await page.locator('#adv').getAttribute('data-page'),'4-input-0');
 assert.equal(await page.locator('#adv .adv-line').innerText(),'接续最新');
 assert.equal(await web.evaluate(c=>c.state().then(s=>s.session?.count)),4);
 await button('#mode').click();
 assert.equal(await warnsOnLeave(),false);
 await button('#composer [data-page=ideas]').click();
 await button('#hint').fill('一起散步');
 assert.equal(await warnsOnLeave(),true);
 await button('#suggest').click();
 await until(c=>!c.draft.disabled&&c.field('hint').value===''&&!!document.querySelector<HTMLElement>('#options button:enabled'));
 assert.equal(await warnsOnLeave(),false);
 await close();
 await web.evaluate(c=>c.openPage('settings'));
 await button('#retry-image').click();
 assert.ok((await button('#confirm-text').innerText()).includes('第 4 回合'));
 await button('#confirm [data-variant=quiet]').click();
 await close();
 await button('#composer [data-page=ideas]').click();
 await button('#options button:first-child').first().click();
 await until(c=>!c.panel.open&&!!document.getElementById('turn-5')&&!c.draft.disabled);
}

async function checkStagedChoreography(
 page: Page,
 until: WaitForState,
 desktop: BrowserSession['setViewport'],
 touchViewport: (width:number,height:number)=>Promise<void>,
 errors: BrowserSession['errors'],
 screenshot: (name:string)=>Promise<void>
) {
 const beforePageErrors=errors.pageErrors.length;
 const beforeConsoleErrors=errors.consoleErrors.length;
 const emptyPose={playerNear:null,nearPlayer:[],facing:null,pan:0,leaning:[]};
 const diagPose={playerNear:null,nearPlayer:['chocola'],facing:null,pan:0,leaning:[]};
 const turnNearPose={playerNear:null,nearPlayer:['chocola','vanilla'],facing:'vanilla',pan:8,leaning:[]};
 const leanPose={...turnNearPose,leaning:[{id:'chocola',dir:-1 as const}]};
 const solo=[{id:'vanilla',x:50,focus:true,expression:null}];
 const pair=[
  {id:'vanilla',x:31,focus:false,expression:null},
  {id:'chocola',x:69,focus:true,expression:null}
 ];
 const stagedHistory: HistoryPage = {
  before:0,opening:null,openingTime:null,openingBackground:null,
  assets:{backgrounds:[],portraits:true},
  turns:[{
   turn:1,time:'2026-09-04T08:05:00+09:00',input:'',
   body:[
    '香草：*整理盘子*早上好。',
    '巧克力：*小跑进来*店长早安！',
    '香草：*挪近半步*我转向香草看去。',
    '巧克力：*凑向香草*蛋糕烤好了吗？',
    '巧克力：*直起身*那我来端吧。'
   ].join('\n'),
   backgrounds:['/adv/living-dawn.png','/adv/living-dawn.png','/adv/living-morning.png','/adv/living-night.png','/adv/living-night.png'],
   transitions:[null,null,'gradual','light','skip'],
   direction:[
    {
     camera:'normal',cue:'cut',action:null,actors:solo,
     staging:{before:[],start:emptyPose,state:emptyPose,lens:2,moves:[]}
    },
    {
     camera:'normal',cue:'enter',action:null,actors:pair,
     staging:{
      before:['vanilla'],start:emptyPose,state:diagPose,lens:2,
      moves:[{p:2,op:'enter_toward',who:'chocola',to:'玩家',side:'right',evidence:'小跑进来'}]
     }
    },
    {
     camera:'normal',cue:'hold',action:null,actors:pair,
     staging:{
      before:['vanilla','chocola'],start:diagPose,state:turnNearPose,lens:2,
      moves:[
       {p:3,op:'turn',who:'玩家',to:'vanilla',side:'left',evidence:'转向香草'},
       {p:3,op:'toward',who:'vanilla',to:'玩家',side:'auto',evidence:'挪近半步'}
      ]
     }
    },
    {
     camera:'normal',cue:'hold',action:null,actors:pair,
     staging:{
      before:['vanilla','chocola'],start:turnNearPose,state:leanPose,lens:2,
      moves:[{p:4,op:'lean_hold',who:'chocola',to:'vanilla',side:'auto',evidence:'凑向香草'}]
     }
    },
    {
     camera:'normal',cue:'hold',action:null,actors:pair,
     staging:{
      before:['vanilla','chocola'],start:leanPose,state:turnNearPose,lens:2,
      moves:[{p:5,op:'straighten',who:'chocola',to:null,side:'auto',evidence:'直起身'}]
     }
    }
   ]
  }]
 };
 for(const [label,resize,width,height] of [
  ['desktop',desktop,1440,810],
  ['tablet',touchViewport,1024,768],
  ['mobile',touchViewport,568,320]
 ] as const){
  await resize(width,height);
  const mounted=await page.evaluateHandle(async history=>{
   const modulePath='/adv/replay.js';
   const reader:Replay=await import(modulePath);
   const root=document.createElement('div');
   root.id='staging-check';
   Object.assign(root.style,{position:'fixed',inset:'0',zIndex:'100'});
   document.body.append(root);
   const instance=reader.mountReplay(root,history,'走位验收',{turn:1,previous:false},{speed:'fast'});
   if(!instance)throw Error('Missing staging-check reader');
   return instance;
  },stagedHistory);
  try{
   await until(c=>c.element('staging-check').dataset.page==='1-0'&&c.element('staging-check').dataset.complete==='true');
   // Advance to enter_toward page and verify smooth settled state (opacity=1, scale=1.4, foreground zIndex, no overflow)
   await mounted.evaluate(r=>r.advance());
   await until(c=>c.element('staging-check').dataset.page==='1-1'&&c.element('staging-check').dataset.complete==='true');
   const diagState=await page.evaluate(()=>{
    const root=document.getElementById('staging-check')!;
    const v=root.querySelector<HTMLElement>('[data-actor=vanilla]')!;
    const ch=root.querySelector<HTMLElement>('[data-actor=chocola]')!;
    const vBox=v.getBoundingClientRect(), chBox=ch.getBoundingClientRect();
    return {
     overflow:document.body.scrollWidth>innerWidth,
     chOpacity:ch.style.opacity,
     chTransform:ch.style.transform,
     chZ:Number(ch.style.zIndex),
     vZ:Number(v.style.zIndex),
     vCenter:vBox.left+vBox.width/2,
     chCenter:chBox.left+chBox.width/2,
     mid:innerWidth/2
    };
   });
   assert.equal(diagState.overflow,false,label+' enter_toward overflow');
   assert.equal(diagState.chOpacity,'1');
   assert.match(diagState.chTransform,/scale\(1\.4\)/);
   assert(diagState.chZ>diagState.vZ,JSON.stringify(diagState));
   assert(diagState.vCenter<diagState.mid&&diagState.vCenter<diagState.chCenter,JSON.stringify(diagState));

   // Inspect both decoded backgrounds during a turn and an approach. Sample
   // in the page's own animation loop so screenshot I/O can't skew the test.
   const blend=await mounted.evaluate(async r=>{
    r.advance();
    while(r.bookmark().elapsed<420&&!r.bookmark().complete)await new Promise(requestAnimationFrame);
    r.suspend('all');
    const root=document.getElementById('staging-check')!;
    const layers=Array.from(root.querySelectorAll<HTMLElement>('.adv-bg:not([hidden])'),el=>{
     const css=getComputedStyle(el);
     return {opacity:Number(css.opacity),transform:css.transform,origin:css.transformOrigin};
    });
    const actors=Array.from(root.querySelectorAll('.adv-actor'),el=>getComputedStyle(el).opacity);
    return {layers,actors};
   });
   assert.equal(blend.layers.length,2,JSON.stringify(blend));
   assert.equal(blend.layers[0].opacity,1);
   assert(blend.layers[1].opacity>0&&blend.layers[1].opacity<1,JSON.stringify(blend));
   assert.equal(blend.layers[0].transform,blend.layers[1].transform);
   assert.equal(blend.layers[0].origin,blend.layers[1].origin);
   assert.deepEqual(blend.actors,['1','1']);
   await screenshot('blend-'+label);
   await mounted.evaluate(r=>r.suspend(null));
   await until(c=>c.element('staging-check').dataset.page==='1-2'&&c.element('staging-check').dataset.complete==='true');
   const turnState=await page.evaluate(()=>{
    const root=document.getElementById('staging-check')!;
    const bg=root.querySelector<HTMLElement>('.adv-bg:not(.adv-out)')!;
    const v=root.querySelector<HTMLElement>('[data-actor=vanilla]')!;
    return {
     overflow:document.body.scrollWidth>innerWidth,
     bgTransform:bg.style.transform,
     vTransform:v.style.transform,
     vTranslate:v.style.translate
    };
   });
   assert.equal(turnState.overflow,false,label+' turn overflow');
   assert.match(turnState.bgTransform,/translateX\(8cqw\) scale\(1\.17\)/);
   assert.match(turnState.vTransform,/scale\(1\.4\)/);
   assert(turnState.vTranslate.includes('8cqw'),turnState.vTranslate);

   // Advance to lean_hold page and confirm preserved dir=-1 tilt
   await mounted.evaluate(r=>r.advance());
   await until(c=>c.element('staging-check').dataset.page==='1-3'&&c.element('staging-check').dataset.complete==='true');
   const leanState=await page.evaluate(()=>{
    const root=document.getElementById('staging-check')!;
    const ch=root.querySelector<HTMLElement>('[data-actor=chocola]')!;
    return {overflow:document.body.scrollWidth>innerWidth,transform:ch.style.transform};
   });
   assert.equal(leanState.overflow,false,label+' lean_hold overflow');
   assert.match(leanState.transform,/rotate\(-3deg\)/);
   await screenshot('staging-'+label);

   // A time skip with the same background still blacks out the stage. Keep
   // the new dialogue and the straighten action out of the black interval.
   const blackout=await mounted.evaluate(async r=>{
    r.advance();
    const root=document.getElementById('staging-check')!;
    const art=root.querySelector('.adv-art')!;
    const black=()=>Number(getComputedStyle(art,'::before').opacity);
    while(black()<1&&!r.bookmark().complete)await new Promise(requestAnimationFrame);
    r.suspend('all');
    return {black:black(),words:root.querySelector('.adv-line')!.textContent,elapsed:r.bookmark().elapsed};
   });
   assert.equal(blackout.black,1);
   assert(!blackout.words.includes('那我来端吧'));
   await screenshot('blackout-'+label);
   assert.equal(await mounted.evaluate(r=>r.bookmark().elapsed),blackout.elapsed);
   await mounted.evaluate(r=>r.suspend(null));
   await until(c=>c.element('staging-check').dataset.page==='1-4'&&c.element('staging-check').dataset.complete==='true');
   const upState=await page.evaluate(()=>{
    const root=document.getElementById('staging-check')!;
    const ch=root.querySelector<HTMLElement>('[data-actor=chocola]')!;
    return {overflow:document.body.scrollWidth>innerWidth,transform:ch.style.transform};
   });
   assert.equal(upState.overflow,false,label+' straighten overflow');
   assert.match(upState.transform,/rotate\(0deg\)/);
   assert.equal(await page.locator('#staging-check .adv-art').evaluate(el=>getComputedStyle(el,'::before').opacity),'0');
   assert.match(await page.locator('#staging-check .adv-line').innerText(),/那我来端吧/);
  }finally{
   await mounted.evaluate(r=>{
    r.destroy();
    document.getElementById('staging-check')?.remove();
   });
   await mounted.dispose();
  }
 }
 assert.deepEqual(errors.pageErrors.slice(beforePageErrors),[]);
 assert.deepEqual(errors.consoleErrors.slice(beforeConsoleErrors),[]);
}
