// Run with Node 22+, Chrome, NEKOS_TEST_TLS and a compiled Rust test binary.
import {spawn, type ChildProcessWithoutNullStreams} from 'node:child_process';
import {readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {once} from 'node:events';
import {connect} from 'node:tls';
import {setTimeout as wait} from 'node:timers/promises';
import assert from 'node:assert/strict';
import {preview} from './adv-preview.ts';
import type {Page, Route} from 'playwright-core';
import {withBrowser, type BrowserSession} from './browser.ts';

type WaitForState = (expression: string) => Promise<void>
declare global {
 interface Window {
  api(path: string,body?:unknown,headers?:Record<string,string>): Promise<unknown>
  transitionReader: {goTo(index:number):void}
 }
}

async function pairingUrl(fixture: ChildProcessWithoutNullStreams) {
 let log='';
 for await(const chunk of fixture.stderr.iterator({destroyOnReturn:false})){
  log+=chunk;
  const found=log.match(/https:\/\/127\.0\.0\.1:18443\/#\w{64}/);
  if(found){fixture.stderr.resume();return found[0]}
 }
 throw Error(log);
}

const fixture=spawn(process.argv[2],['web_browser_fixture','--ignored','--nocapture'],{windowsHide:true});
await once(fixture,'spawn');
const interrupt=new AbortController();
process.once('SIGINT',()=>interrupt.abort());
try {
 const url=await pairingUrl(fixture);
 assert(process.env.NEKOS_TEST_TLS,'Set NEKOS_TEST_TLS to the test certificate directory')
 const tls=connect({host:'127.0.0.1',port:18443,ca:await readFile(join(process.env.NEKOS_TEST_TLS,'root.crt'))});
 try {
  await once(tls,'secureConnect');
  assert.equal(tls.getProtocol(),'TLSv1.3');
  assert.equal(tls.getCipher().standardName,'TLS_AES_256_GCM_SHA384');
 } finally {
  tls.destroy();
 }
 await withBrowser(browser=>exercise(url,browser),{signal:interrupt.signal,ignoreHTTPSErrors:true});
 console.log('Web client Chrome + TLS offline fixture passed');
} finally {
 if(fixture.exitCode===null&&fixture.signalCode===null){
  const closed=once(fixture,'close');
  fixture.kill();
  await closed;
 }
}

async function exercise(url:string,{page,cdp,setViewport,errors}:BrowserSession) {
 async function screenshot(name:string){
  if(!process.env.NEKOS_TEST_SCREENSHOTS)return;
  // Capture in the same CDP session that set the device scale on this live page.
  const {data}=await cdp.send('Page.captureScreenshot',{format:'png'});
  await writeFile(join(process.env.NEKOS_TEST_SCREENSHOTS,name+'.png'),Buffer.from(data,'base64'));
 }
 async function until(expr:string) {
  // Keep the page's CSP. Poll from Node so async API checks finish before the next read.
  const deadline=performance.now()+12000;
  do {
   if(await page.evaluate(expr))return;
   await wait(80);
  } while (performance.now()<deadline);
  throw Error([expr,await page.locator('body').innerText(),...errors.pageErrors].join('\n'));
 }
 async function background(id:string){
  await until("Array.from(document.querySelectorAll('#adv .adv-bg')).some(img=>!img.hidden&&!img.classList.contains('adv-out')&&img.naturalWidth>0&&new URL(img.src).pathname==='/adv/"+id+".png')");
 }
 // Drive the shipped module through its DOM. Protocol assertions make independent
 // requests and never need a production global or access to Solid internals.
 await page.addInitScript(()=>{
  const $=(id:string)=>document.getElementById(id);
  const typeDraft=(value:string)=>{
   const draft=$('draft') as HTMLTextAreaElement;
   draft.value=value;
   draft.dispatchEvent(new Event('input',{bubbles:true}));
  };
  const openPage=(id:string)=>{
   const shortcut=document.querySelector<HTMLElement>('#composer [data-page="'+id+'"]');
   if(shortcut?.offsetWidth){shortcut.click();return}
   $('menu')!.click();
   document.querySelector<HTMLElement>('#home [data-page="'+id+'"]')!.click();
  };
  const api=async(path:string,body?:unknown,headers:Record<string,string>={})=>{
   const res=await fetch('/api/'+path,{headers:body?{'Content-Type':'application/json'}:headers,
    method:body?'POST':'GET',body:body?JSON.stringify(body):undefined});
   if(!res.ok)throw Error(String(res.status));
   return path==='export'?res.blob():res.json();
  };
  const execute=async (input:string)=>api('command',{input,id:crypto.randomUUID(),version:(await api('state')).version});
  const connected=()=>$('link')?.dataset.ok==='true';
  Object.assign(window,{$,typeDraft,openPage,api,execute,connected});
 });
 const touchViewport=(width:number,height:number)=>setViewport(width,height,{mobile:true,dpr:2});
 const desktop=setViewport;
 await desktop(1440,900);
 // Visiting the root first turns the pairing link into a same-document navigation.
 await page.goto(new URL('/',url).href);
 await until('document.querySelector("#story-connect")');
 await page.goto(url);
 await until('document.querySelector("#pages .intro [data-variant=primary]")');
 assert.equal(await page.evaluate('location.hash+document.cookie'),'');
 assert.equal(await page.evaluate("fetch('/api/state',{credentials:'omit'}).then(r=>r.status)"),401);
 assert.equal(await page.evaluate(token=>window.api('pair',{token}).catch(()=>true),new URL(url).hash.slice(1)),true);
 assert.equal(await page.evaluate("composer.hidden&&$('mode').disabled"),true);
 await screenshot('desktop-start');
 const publicContent=await page.evaluate(async()=>{
  const res=await fetch('/content.json');
  return {cache:res.headers.get('cache-control'), data:await res.json()};
 });
 assert.equal(publicContent.cache,'no-store');
 assert.deepEqual(Object.keys(publicContent.data).sort(),['notice','portraits']);
 assert.equal(publicContent.data.notice,(await readFile(new URL('../content/nekopara/NOTICE.md',import.meta.url),'utf8')).trim());
 await page.locator('#menu').click();
 await page.locator('#home [data-page=guide]').click();
 await page.locator('#content-notice').waitFor();
 assert.equal(await page.locator('#content-notice').innerText(),publicContent.data.notice);
 for (const [width,height] of [[1440,900],[820,1024],[390,844],[844,390]]){
  if(width!==1440) await touchViewport(width,height);
  await until('innerWidth==='+width);
  assert(await page.locator('#content-notice').evaluate(el=>el.scrollWidth<=el.clientWidth));
  await screenshot('notice-'+width);
 }
 await desktop(1440,900);
 await page.keyboard.press('Escape');
 await until("!$('panel').open");

 await page.locator('#pages button').first().click();
 await until("document.querySelector('#scenes button:not(:disabled)')");
 await page.locator('#scenes button').first().click();
 await until("api('state').then(state=>state.session?.count===0&&!$('mode').disabled&&!draft.disabled&&!state.active)");
 assert.equal(await page.evaluate("api('state').then(s=>!document.body.innerText.includes(s.session.id.slice(-8)))"),true);
 await page.evaluate("typeDraft('模式切换保留草稿')");
 await page.locator('#mode').click();
 await until("$('adv').dataset.ready==='yes'&&$('adv').dataset.complete==='true'");
 const clock=page.locator('#adv .adv-head time');
 assert.equal(await clock.innerText(),'9 月 4 日 08:00');
 assert.equal(await clock.getAttribute('datetime'),'2026-09-04T08:00:00+09:00');
 assert.equal(await page.locator('#adv-ideas svg, [data-page=ideas] svg').count(),0);
 assert.equal(await page.locator('.adv-who.is-narration').evaluate(el=>getComputedStyle(el,'::before').content),'none');
 assert.equal(await page.evaluate("navigator.maxTouchPoints===0&&innerWidth===1440"),true);
 await background('living-morning');
 await screenshot('desktop-opening');
 await page.locator('#adv [data-action=guide]').click();
 await until("$('adv-guide').open&&$('adv-guide').querySelector('kbd')");
 assert.equal(await page.locator('#adv-guide').getAttribute('data-theme'),'adv');
 await screenshot('desktop-reading-help');
 await page.keyboard.press('Escape');
 await until("!$('adv-guide').open&&document.activeElement===$('adv')");
 await page.keyboard.press('h');
 await until("$('adv').classList.contains('adv-hidden')");
 await page.keyboard.press('h');
 await page.keyboard.press('l');
 await until("document.querySelector('#adv dialog[open]')");
 assert.equal(await page.locator('#adv-log').getAttribute('data-theme'),'adv');
 await page.locator('#adv-log [data-action=close]').click();
 await until("document.activeElement===$('adv')");
 await page.keyboard.press('ArrowRight');
 await until("document.activeElement===draft&&!$('composer').hidden");
 await page.keyboard.press('Escape');
 await until("$('composer').hidden&&draft.value==='模式切换保留草稿'");
 await page.locator('#mode').click();
 await touchViewport(390,844);
 await page.evaluate("$('mode').click()");
 await until("$('adv').dataset.ready==='yes'&&$('adv').dataset.turn==='0'");
 await until("document.querySelector('.adv-rotate').offsetHeight>0");
 assert.equal(await page.evaluate("document.querySelector('.adv-stage').offsetHeight===0&&$('mode').offsetWidth>0"),true);
 await touchViewport(844,390);
 await until("document.querySelector('.adv-stage').offsetHeight>0&&$('adv').dataset.complete==='true'");
 await until("document.querySelector('#adv .adv-bg')?.naturalWidth>0");
 assert.equal(await page.evaluate("new URL(document.querySelector('#adv .adv-bg').src).pathname"),'/adv/living-morning.png');
 assert.equal(await page.evaluate("fetch('/adv/../runtime.toml').then(r=>r.status)"),404);
 for (const path of ['/adv/index.html','/adv/manifest.json','/adv/unlisted.png','/adv/unknown.png']) {
  assert.equal(await page.evaluate(path=>fetch(path).then(r=>r.status),path),404);
 }
 const catalog=JSON.parse(await readFile(new URL('../content/nekopara/assets/backgrounds/manifest.json',import.meta.url),'utf8'));
 for(const {id} of catalog.backgrounds){
  const path='/adv/'+id+'.png';
  assert.equal(await page.evaluate(path=>fetch(path).then(r=>r.ok&&r.headers.get('content-type')==='image/png'),path),true,path);
 }
 assert.equal(await page.evaluate("document.querySelector('[data-speed]').selectedOptions[0].text"),'标准');
 await page.evaluate("$('menu').click()");
 assert.equal(await page.locator('#panel').getAttribute('data-theme'),'adv');
 for (const [width,height] of [[568,320],[844,390]]) {
  await touchViewport(width,height);
  await until("innerWidth==="+width);
  assert.equal(await page.evaluate(`(() => {
    const body=panel.querySelector('[data-scroll-area]');
    const last=$('home').lastElementChild.getBoundingClientRect();
    return panel.open&&body.scrollHeight===body.clientHeight&&panel.scrollHeight===panel.clientHeight
      && last.bottom<=body.getBoundingClientRect().bottom&&last.right<=innerWidth;
  })()`),true);
 }
 await page.locator('#home [data-page=saves]').click();
 await page.locator('#saves [role=tab][aria-selected=true]').waitFor();
 const tabs=page.locator('#saves [role=tab]');
 await tabs.first().focus();
 for(const [key,target] of [['ArrowRight','new'],['End','fork'],['Home','load']]) {
  await page.keyboard.press(key);
  await until(`document.activeElement.matches('#saves [role=tab][aria-selected=true][data-save-page=${target}]')
    &&document.getElementById(document.activeElement.getAttribute('aria-controls'))?.offsetWidth>0`);
 }
 await page.locator('#panel [data-action=return]').click();
 await until("!$('home').hidden");
 await page.evaluate("panel.querySelector('[data-action=close]').click()");
 await until('!panel.open');
 await page.locator('[data-speed]').selectOption('fast');
 await page.locator('#mode').click();
 assert.equal(await page.evaluate("!story.hidden&&draft.value==='模式切换保留草稿'"),true);
 await page.evaluate("$('mode').click()");
 await until("story.hidden&&$('adv').dataset.ready==='yes'");
 assert.equal(await page.evaluate("document.querySelector('[data-speed]').value"),'fast');
 for (const [resize,width,height] of [[desktop,1440,900],[desktop,1920,1080],[touchViewport,1024,768],[touchViewport,568,320],[touchViewport,844,390]] as const) {
  await resize(width,height);
  assert.equal(await page.evaluate("navigator.maxTouchPoints>0"),resize===touchViewport);
  assert.equal(await page.evaluate("devicePixelRatio"),resize===touchViewport?2:1);
  await until("$('adv').offsetHeight===innerHeight&&$('composer').hidden");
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
  assert.equal(await page.evaluate(`['.adv-head div','.adv-title'].every(q=>{
    const el=document.querySelector(q);
    return el.scrollWidth<=el.clientWidth && el.scrollHeight<=el.clientHeight;
  })`),true);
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
  assert.equal(await page.evaluate(`(() => {
    const prompt=getComputedStyle(draft,'::placeholder'),input=getComputedStyle(draft);
    return draft.matches(':placeholder-shown')&&draft.scrollHeight===draft.clientHeight
      &&parseFloat(prompt.fontSize)<parseFloat(input.fontSize)&&prompt.lineHeight===input.lineHeight;
  })()`),true);
  assert.deepEqual(await page.locator('#composer').boundingBox(),band);
  await page.locator('#draft').fill('一行长草稿。\n'.repeat(12));
  assert.deepEqual(await page.locator('#composer').boundingBox(),band);
  assert.equal(await page.evaluate(`draft.getBoundingClientRect().top >= $('author').getBoundingClientRect().bottom
   && draft.scrollHeight>draft.clientHeight && draft.getBoundingClientRect().bottom<=innerHeight`),true);
  await page.evaluate("draft.setSelectionRange(2,5)");
  await page.locator('#reply-history').click();
  assert.equal(await page.locator('#adv-log [aria-current=page]').isVisible(),true);
  await page.locator('#adv-log [data-action=close]').click();
  await until('document.activeElement===draft');
  assert.deepEqual(await page.evaluate('[draft.selectionStart,draft.selectionEnd]'),[2,5]);
  await page.locator('#draft').fill('模式切换保留草稿');
  await page.locator('#composer [data-page=ideas]').click();
  assert.equal(await page.locator('.adv-line').isVisible(),true);
  assert.deepEqual(await page.locator('.adv-box').boundingBox(),band);
  assert.equal(await page.locator('#composer').isVisible(),false);
  await page.locator('#panel [data-action=close]').click();
  await page.locator('#resume').click();
  assert.equal(await page.evaluate(`document.querySelector('.adv-tools nav').getBoundingClientRect().right <= $('reply').getBoundingClientRect().left
    && document.querySelector('.adv-head div').getBoundingClientRect().left >= $('menu').getBoundingClientRect().right
    && document.body.scrollWidth<=innerWidth`),true);
 }
 await page.evaluate("$('reply').click()");
 assert.equal(await page.evaluate("$('composer').offsetWidth===innerWidth&&$('composer').getBoundingClientRect().bottom===innerHeight"),true);
 assert.equal(await page.evaluate("!$('composer').hidden&&document.activeElement===draft&&draft.value==='模式切换保留草稿'"),true);
 await page.evaluate("$('resume').click()");
 assert.equal(await page.evaluate("$('composer').hidden&&draft.value==='模式切换保留草稿'"),true);
 await page.evaluate("$('reply').click()");
 await touchViewport(844,225);
 await until("$('draft').getBoundingClientRect().bottom<=innerHeight&&$('send').offsetWidth>0");
 await touchViewport(390,844);
 await until("!$('adv').inert&&$('composer').hidden");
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
  await until("composer.hidden&&draft.disabled&&document.querySelector('#adv [data-pending-reply]')?.textContent==='早安'");
  assert.equal(await page.locator('#adv .adv-name').innerText(),'嘉祥');
  assert.equal(await page.locator('#turn-1').count(),0);
  await page.keyboard.press('ArrowRight');
  await screenshot('mobile-pending-reply');
  await page.locator('#adv [data-action=history]').click();
  assert.equal(await page.locator('#adv-log [data-kind=input]').count(),0);
  await page.locator('#adv-log [data-action=close]').click();
  await until("document.querySelector('#adv [data-pending-reply]')?.textContent==='早安'");
 } finally { releaseTurn.resolve() }
 await until("api('state').then(state=>state?.session?.count===1&&$('pages')?.textContent.includes('欢迎回来'))");
 await until("!draft.disabled&&draft.value===''");
 await until("$('adv').dataset.page==='1-input-0'&&$('adv').dataset.complete==='true'");
 assert.equal(await page.locator('[data-pending-reply]').count(),0);
 assert.equal(await clock.innerText(),'9 月 4 日 08:01');
 assert.equal(await page.evaluate("$('composer').hidden&&document.querySelector('#adv .adv-name').textContent==='嘉祥'"),true);
 assert.equal(await page.evaluate("document.querySelector('#adv .adv-line').textContent"),'早安');
 assert.equal(await page.evaluate("document.querySelector('#adv .adv-context')"),null);
 await page.evaluate("document.querySelector('#adv [data-action=advance]').click()");
 await until("$('adv').dataset.page==='1-0'&&$('adv').dataset.complete==='true'");
 assert.equal(await clock.getAttribute('datetime'),await page.locator('#turn-1 .turn-meta time').getAttribute('datetime'));
 assert.equal(await page.evaluate("document.querySelector('#adv .adv-line').textContent"),'门铃响了。');
 await background('shop-day');
 await screenshot('mobile-shop');
 await page.keyboard.press('ArrowLeft');
 await until("$('adv').dataset.page==='1-input-0'&&$('adv').dataset.complete==='true'");
 await background('living-morning');
 await screenshot('mobile-input');
 await page.keyboard.press('ArrowRight');
 await until("$('adv').dataset.page==='1-0'&&$('adv').dataset.complete==='true'");
 await background('shop-day');
 await page.evaluate("document.querySelector('#adv [data-action=advance]').click()");
 await until("$('adv').dataset.complete==='true'&&document.querySelector('#adv .adv-line').textContent.includes('欢迎回来')");
 assert.equal(await page.evaluate("document.querySelector('#adv .adv-name').textContent"),'香草');
 await until("document.querySelector('#adv .adv-actor[data-actor=vanilla]')?.naturalWidth===1200")
 assert.equal(await page.locator('#adv .adv-actor').getAttribute('data-camera'),'normal')
 assert.equal(await page.evaluate("fetch('/api/adv/actors/v1-internal/azuki.png').then(r=>r.status)"),404)
 const info=await page.evaluate("fetch('/api/adv/actors/v1-internal/vanilla.png').then(r=>[r.status,r.headers.get('cache-control')])")
 assert.deepEqual(info,[200,'no-store'])
 assert.equal(await page.evaluate("fetch('/adv/actors/v1-internal/vanilla.png').then(r=>r.status)"),404)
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
 assert.equal(await page.evaluate("$('adv').dataset.page"),'1-1');
 await page.evaluate("document.querySelector('#adv [data-action=advance]').click()");
 assert.equal(await page.evaluate("api('state').then(state=>document.activeElement===draft&&state.session.count===1)"),true);
 assert.equal(await page.locator('#author').innerText(),'嘉祥');
 assert.ok(!(await page.locator('#composer').innerText()).includes('欢迎回来'));
 await page.evaluate("$('resume').click();openPage('settings');$('size').value='22';$('size').dispatchEvent(new Event('change',{bubbles:true}));panel.close()");
 assert.equal(await page.evaluate("getComputedStyle(document.querySelector('#adv .adv-line')).fontSize"),'22px');
 await page.evaluate("$('theme').value='dark';$('theme').dispatchEvent(new Event('change',{bubbles:true}))");
 const dark=await page.evaluate("getComputedStyle($('adv')).backgroundColor");
 await page.evaluate("$('theme').value='light';$('theme').dispatchEvent(new Event('change',{bubbles:true}))");
 assert.notEqual(dark,await page.evaluate("getComputedStyle($('adv')).backgroundColor"));
 await page.evaluate("document.querySelector('#adv [data-action=hide]').click()");
 assert.equal(await page.evaluate("$('adv').classList.contains('adv-hidden')"),true);
 await page.evaluate("document.querySelector('#adv [data-action=advance]').click()");
 assert.equal(await page.evaluate("$('adv').classList.contains('adv-hidden')"),false);
 await page.locator('#reply').click();
 await page.locator('#draft').fill(':options');
 await page.locator('#send').click();
 await until("api('state').then(state=>state?.active?.cancel&&!$('cancel').hidden&&state.active.phase!=='处理中')");
 assert.equal(await page.evaluate("execute(':continue').catch(e=>'busy')"),'busy');
 assert.equal(await page.evaluate("draft.disabled&&draft.value===':options'"),true);
 assert.equal(await page.locator('[data-pending-reply]').count(),0);
 await touchViewport(844,225);
 await until("$('cancel').offsetHeight>0&&$('cancel').getBoundingClientRect().bottom<=innerHeight");
 await page.locator('#panel [data-action=close]').click();
 await until('!panel.open');
 await page.evaluate("openPage('saves')");
 await until("panel.open&&!!document.querySelector('#saves [data-menu-status]')");
 await page.locator('#panel #cancel').click();
 await touchViewport(844,390);
 await until("api('state').then(state=>state.last.status==='cancelled'&&!draft.disabled)");
 await until("document.querySelector('#list [aria-current=true]')&&!draft.disabled");
 assert.equal(await page.evaluate("draft.value"),':options');
 await page.locator('#panel [data-action=close]').click();
 await until('!panel.open');
 await page.locator('#adv-ideas').click();
 await page.locator('#hint').fill('看看早晨的街道');
 await page.keyboard.press('Control+Enter');
 await until("api('state').then(state=>state?.active?.cancel&&!$('cancel').hidden&&state.active.phase!=='处理中')");
 await page.reload();
 await until("api('state').then(state=>state.active?.cancel&&$('draft')?.disabled)");
 assert.equal(await page.locator('#size').inputValue(),'22');
 assert.equal(await page.locator('#theme').inputValue(),'light');
 await until("$('adv').dataset.ready==='yes'&&story.hidden");
 await page.evaluate("$('cancel').click()");
 await until("api('state').then(state=>state.last.status==='cancelled'&&!state.active&&state?.session?.count===1&&!draft.disabled)");
 await page.locator('#reply').click();
 await page.locator('#draft').fill('这份草稿不能被覆盖');
 await page.locator('[data-run=":retry"]').click();
 assert.equal(await page.locator('#preview').textContent(),'看看早晨的街道');
 await page.locator('#accept').click();
 await until("api('state').then(state=>state?.session?.options?.length===1&&!state.active&&!draft.disabled)");
 assert.equal(await page.evaluate("panel.open&&!$('ideas').hidden"),true);
 await until("document.querySelector('#options button:not(:disabled)')");
 assert.equal(await page.locator('#options button').first().innerText(),'嘉祥：看看茶具。');
 assert.equal(await page.locator('#options button:last-child svg').isVisible(),true);
 await page.getByRole('button',{name:'写方向'}).click();
 assert.equal(await page.locator('#hint').isVisible(),true);
 await page.locator('#hint').fill('先保留这个方向');
 await page.getByRole('button',{name:'看建议'}).click();
 assert.equal(await page.locator('#hint').isVisible(),false);
 const refresh=page.waitForRequest(req=>req.url().endsWith('/api/command'));
 await page.getByRole('button',{name:'换一组'}).click();
 assert.equal((await refresh).postDataJSON().input,':options');
 await until("!draft.disabled&&document.querySelector('#options button:enabled')");
 assert.equal(await page.locator('#hint').inputValue(),'先保留这个方向');
 // Exercise an overflowing list without sending extra commands or changing the saved options.
 await page.evaluate(`window.scroller=panel.querySelector('[data-scroll-area]');
  for(let i=0;i<8;i++)$('options').append($('options').firstElementChild.cloneNode(true));
  window.headerTop=panel.querySelector('header').getBoundingClientRect().top`);
 assert.equal(await page.evaluate("scroller.scrollHeight>scroller.clientHeight&&scroller.scrollWidth===scroller.clientWidth"),true);
 const touch=(type:'touchStart'|'touchMove'|'touchEnd',y?:number)=>cdp.send('Input.dispatchTouchEvent',{type,touchPoints:y?[{x:300,y}]:[]});
 const list=await page.locator('#panel [data-scroll-area]').boundingBox();
 assert(list);
 await touch('touchStart',list.y+list.height-10);
 for(const fraction of [.8,.65,.5,.35,.2])await touch('touchMove',list.y+fraction*list.height);
 await touch('touchEnd');
 await until("scroller.scrollTop>0");
 await page.evaluate("scroller.scrollTop=scroller.scrollHeight");
 assert.equal(await page.evaluate(`panel.scrollTop===0&&panel.querySelector('header').getBoundingClientRect().top===headerTop
  &&$('options').lastElementChild.getBoundingClientRect().bottom<=scroller.getBoundingClientRect().bottom+1`),true);
 // Shrink the open list while the overflow arrow is visible. It must not
 // create scrollable space of its own or obscure the last short choice.
 await page.evaluate(`scroller.scrollTop=0; $('dismiss')?.click();
  $('size').value='18'; $('size').dispatchEvent(new Event('change',{bubbles:true}))`);
 await touchViewport(568,320);
 await until("scroller.hasAttribute('data-more')");
 await page.evaluate("while($('options').childElementCount>3)$('options').lastElementChild.remove()");
 await until("!scroller.hasAttribute('data-more')&&scroller.scrollHeight===scroller.clientHeight");
 assert.equal(await page.evaluate(`(() => {
   const rows=Array.from($('options').children,el=>el.getBoundingClientRect());
   return rows[2].bottom<=panel.querySelector('header').getBoundingClientRect().top
     &&rows[0].top>=document.querySelector('[data-choice-tip]').getBoundingClientRect().bottom
     &&rows[1].top>rows[0].bottom&&rows[2].top>rows[1].bottom;
 })()`),true);
 await touchViewport(844,390);
 await page.evaluate("$('size').value='22'; $('size').dispatchEvent(new Event('change',{bubbles:true}))");
 await page.evaluate(`while($('options').childElementCount>1)$('options').lastElementChild.remove();
  panel.querySelector('[data-action=close]').click()`);
 await until('!panel.open');
 await page.evaluate("openPage('ideas')");
 assert.equal(await page.evaluate("scroller.scrollTop===0&&scroller.scrollHeight===scroller.clientHeight"),true);
 await page.getByRole('button',{name:'编辑第 1 条建议'}).click();
 await page.locator('#append').waitFor();
 assert.equal(await page.locator('#draft').inputValue(),'这份草稿不能被覆盖');
 await page.locator('#append').click();
 await until("draft.value.includes('看看茶具')&&!draft.disabled&&!panel.open&&!$('composer').hidden");
 assert.ok((await page.locator('#draft').inputValue()).startsWith('这份草稿不能被覆盖\n'));
 const keptDraft=await page.locator('#draft').inputValue();
 await page.locator('#composer [data-page=ideas]').click();
 await until("document.querySelector('#options button:not(:disabled)')");
 let privateImage: Route | undefined;
 await page.route('**/api/adv/*',route=>{privateImage=route},{times:1});
 await page.getByRole('button',{name:'嘉祥：看看茶具。'}).click();
 await until('api("state").then(state=>state?.session?.count===2&&!state.active&&!draft.disabled)');
 assert.equal(await page.evaluate("!panel.open&&composer.hidden&&$('adv').dataset.turn==='2'&&document.activeElement===$('adv')"),true);
 assert.equal(await page.locator('#draft').inputValue(),keptDraft);
 await until("document.querySelector('#adv .adv-bg[data-private]')?.hidden&&$('adv').dataset.complete==='true'");
 const hint="getComputedStyle(document.querySelector('#adv .adv-art'),'::after').content";
 assert.ok((await page.evaluate<string>(hint)).includes('等待背景'));
 assert.equal(await page.evaluate("document.querySelector('#adv .adv-bg.adv-out')"),null);
 await screenshot('mobile-wait');
 assert(privateImage);
 assert.equal(privateImage.request().resourceType(),'image');
 await privateImage.abort('failed');
 await until("document.querySelector('#adv .adv-bg[data-private]')?.dataset.failed==='yes'");
 assert.ok((await page.evaluate<string>(hint)).includes('暂不可用'));
 await screenshot('mobile-missing');
 await page.evaluate("document.querySelector('#adv [data-action=replay]').click()");
 await until("document.querySelector('#adv .adv-bg[data-private]')?.naturalWidth>0&&$('adv').dataset.complete==='true'");
 const generated=await page.evaluate<string>("new URL(document.querySelector('#adv .adv-bg[data-private]').src).pathname");
 assert.match(generated,/^\/api\/adv\//);
 assert.equal(await page.evaluate(path=>fetch(path,{credentials:'omit'}).then(r=>r.status),generated),401);
 assert.equal(await page.evaluate(path=>caches.match(path).then(Boolean),generated),false);
 await screenshot('private-lane');
 await desktop(1440,900);
 await screenshot('desktop-lane');
 // Exercise the same reader with a slow public image, including its preload.
 await cdp.send('Network.clearBrowserCache');
 let publicImage: Route | undefined;
 await page.route('**/adv/kitchen-day.png',route=>{publicImage=route},{times:1});
 await page.evaluate(async generated=>{
  const modulePath='/adv/replay.js';
  const reader=await import(modulePath);
  const root=document.createElement('div');
  root.id='transition';
  Object.assign(root.style,{position:'fixed',inset:'0',zIndex:'100'});
  document.body.append(root);
  window.transitionReader=reader.mountReplay(root,{turns:[
   {turn:1,input:'',body:'[店外的步道。]\n[走进厨房。]',backgrounds:[generated,'/adv/kitchen-day.png']}
  ]},'换景',{turn:1,previous:false},{speed:'instant'});
 },generated);
 await until("$('transition').querySelector('.adv-bg[data-private]')?.naturalWidth>0");
 await page.evaluate("transitionReader.goTo(1)");
 await until("$('transition').querySelector('.adv-bg[hidden]')!=null");
 assert.equal(await page.evaluate("$('transition').querySelector('.adv-out,[data-private]')===null"),true);
 await screenshot('desktop-transition');
 assert(publicImage);
 assert.equal(publicImage.request().resourceType(),'image');
 await publicImage.continue();
 await until("$('transition').querySelector('.adv-bg')?.naturalWidth>0");
 await screenshot('desktop-kitchen');
 await page.evaluate("transitionReader.destroy();$('transition').remove();delete window.transitionReader");
 await touchViewport(844,390);
 await page.evaluate("api('state').then(state=>{window.testReq={input:':continue',version:state.version,id:crypto.randomUUID()};return api('command',testReq)})");
 assert.equal(await page.evaluate("api('command',testReq).then(r=>r.duplicate)"),true);
 await until('api("state").then(state=>state?.session?.count===3&&!state.active&&!draft.disabled)');
 assert.equal(await page.evaluate("api('command',{...testReq,id:crypto.randomUUID()}).catch(()=>true)"),true);
 assert.equal(await page.evaluate("execute(':quit').catch(()=>true)"),true);
 assert.equal(await page.evaluate("api('state').then(state=>api('export',null,{'X-Version':state.version})).then(b=>b.text()).then(t=>t.includes('Turns: 3'))"),true);
 await page.reload();
 await until("api('state').then(state=>state.session?.count===3&&$('pages')?.textContent.includes('早安'))");
 await page.evaluate("openPage('debug')");
 await until("$('summary').textContent.length>8");
 await page.getByRole('button',{name:'ADV 演出',exact:true}).click();
 await until("$('summary').textContent.includes('起图 shop-day')&&$('summary').textContent.includes('立绘入镜')");
 await page.evaluate("$('summary').scrollIntoView({block:'end'})");
 await screenshot('mobile-debug');
 await page.locator('#debug-more > summary').click();
 await page.getByRole('button',{name:'演出原文',exact:true}).click();
 await until("$('raw').textContent.includes('shop-day')&&$('raw').textContent.includes('vanilla')&&!$('details').hidden");
 await until("!draft.disabled");
 const original=await page.evaluate<string>("api('state').then(s=>s.session.id)");
 await page.evaluate("panel.close();$('reply').click();typeDraft('原存档草稿');openPage('saves')");
 await until("document.querySelector('#list button[aria-current=true]')&&!$('fork').disabled");
 await page.locator('[data-save-page=fork]').click();
 await page.locator('#turn').fill('');
 await page.locator('#fork').click();
 assert.equal(await page.locator('#turn').getAttribute('aria-invalid'),'true');
 await page.locator('#turn').fill('01');
 await page.evaluate(`window.realFetch=fetch;
  window.fetch=(url,...args)=>url==='/api/history'?Promise.reject(Error('offline')):realFetch(url,...args);
  $('fork').click()`);
 await until("!connected()&&!panel.open&&$('notice').textContent.includes('连接中断')");
 assert.equal(await page.evaluate("$('subtitle').textContent.endsWith('第 3 回合')&&draft.value==='原存档草稿'&&$('adv').dataset.turn==='3'"),true);
 await page.evaluate("window.fetch=realFetch;window.dispatchEvent(new Event('online'))");
 await until("connected()&&$('subtitle').textContent.endsWith('第 1 回合')&&!draft.disabled");
 // The branch starts at turn one, but the opening keeps the root scene's clock.
 assert.equal(await page.evaluate("api('state').then(s=>api('history',null,{'X-Version':s.version,'X-Before':'1'})).then(h=>h.openingTime)"),
   '2026-09-04T08:00:00+09:00');
 assert.equal(await page.evaluate(path=>fetch(path).then(r=>r.status),generated),404);
 assert.equal(await page.evaluate("draft.value"),'');
 await page.evaluate("$('reply').click();typeDraft('分叉草稿');openPage('player')");
 await page.locator('#character').fill('香草');
 await page.locator('#switch').click();
 await until("$('current').textContent.endsWith('香草')&&!panel.open&&!draft.disabled");
 await page.evaluate("openPage('saves')");
 await until("document.querySelector('#list button:not(:disabled)')");
 await page.evaluate(suffix=>Array.from(document.querySelectorAll<HTMLElement>('#list > *')).find(b=>b.textContent?.endsWith(suffix))!.click(),original.slice(-8));
 await until("$('adv').dataset.turn==='3'&&story.hidden&&!draft.disabled");
 assert.equal(await page.evaluate("api('state').then(s=>s.session.id)"),original);
 assert.equal(await page.evaluate("draft.value"),'原存档草稿');
 // Publish a direct choice over SSE while its acceptance reply is still
 // pending, then drop the reply. The choices must not pause the new turn.
 await page.locator('#adv-ideas').click();
 await page.locator('#suggest').click();
 await page.locator('#options button:enabled').first().waitFor();
 const choice=Promise.withResolvers<Route>();
 await page.route('**/api/command',route=>choice.resolve(route),{times:1});
 await page.locator('#options button').first().click();
 const choiceRoute=await choice.promise;
 assert.equal(await page.evaluate("!panel.open&&composer.hidden&&draft.disabled&&document.activeElement===$('adv')"),true);
 assert.equal((await choiceRoute.fetch()).status(),202);
 await until("$('adv').dataset.page==='4-input-0'&&draft.disabled");
 await choiceRoute.abort('failed');
 await until("!draft.disabled&&!panel.open&&$('adv').dataset.page==='4-input-0'");
 assert.equal(await page.locator('#draft').inputValue(),'原存档草稿');
 for(let count=5;count<=16;count++){
  await page.evaluate("$('reply').click();document.querySelector('[data-run=\":continue\"]').click()");
  await until("$('adv').dataset.turn==='"+count+"'&&!draft.disabled");
 }
 await page.reload();
 await until("api('state').then(state=>state.session?.count===16&&$('pages')&&!pages.textContent.includes('早安'))");
 await until("$('adv').dataset.turn==='16'&&!$('adv-earlier').disabled");
 await background('shop-day');
 await touchViewport(320,235);
 assert.equal(await clock.innerText(),'08:16');
 assert.equal(await page.locator('.adv-title').evaluate(el=>el.scrollWidth<=el.clientWidth),true);
 await screenshot('compact-clock');
 assert.equal(await page.evaluate("caches.match('/adv/shop-day.png').then(Boolean)"),false);
 await desktop(1440,900);
 const log="document.querySelector('#adv [data-action=history]').click()";
 await page.evaluate(log);
 assert.equal(await page.evaluate("$('adv-earlier').closest('dialog').open"),true);
 assert.equal(await page.evaluate(`(() => {
  const body=document.querySelector('#adv dialog[open] [data-scroll-area]');
  return body.scrollTop>0&&body.scrollTop+body.clientHeight>=body.scrollHeight-1;
 })()`),true);
 const atEnd=await page.evaluate<number>("document.querySelector('#adv dialog[open] [data-scroll-area]').scrollTop");
 await page.mouse.move(720,450);
 await page.mouse.wheel(0,-180);
 await until("document.querySelector('#adv dialog[open] [data-scroll-area]').scrollTop<"+atEnd);
 const counter=await page.locator('.adv-title').innerText();
 await page.locator('#adv-earlier').click();
 await until("$('adv-earlier').disabled&&$('adv-log').open&&$('adv-log').textContent.includes('早安')");
 assert.equal(await clock.innerText(),'9 月 4 日 08:16');
 assert.equal(await page.locator('#adv-log h3 time').first().innerText(),'9 月 4 日 08:00');
 assert.equal(await page.locator('#adv-log h3 time').last().innerText(),'9 月 4 日 08:16');
 assert.equal(await page.locator('.adv-title').innerText(),counter);
 assert.equal(await page.evaluate("$('adv').dataset.turn"),'16');
 await page.evaluate("$('adv-latest').click()");
 await page.evaluate(log);
 assert.equal(await page.evaluate("document.querySelector('#adv dialog[open]').textContent.split('嘉祥：早安').length"),2);
 await page.evaluate("document.querySelector('#adv [data-page-index]').click()");
 await until("$('adv').dataset.turn==='0'");
 assert.equal(await clock.innerText(),'9 月 4 日 08:00');
 await page.locator('#adv [data-action=history]').click();
 await page.locator('#adv [data-action=fork]').click();
 await until("panel.open&&!$('branch').hidden&&!$('fork').disabled");
 assert.equal(await page.locator('#turn').inputValue(),'0');
 await page.locator('#panel [data-action=close]').click();
 await until('!panel.open');
 await page.locator('#adv-ideas').click();
 await page.locator('#suggest').click();
 await page.locator('#options button:enabled').first().waitFor();
 assert.ok((await page.locator('#ideas [data-choice-review]').innerText()).includes('第 16 回合'));
 await page.locator('#options button').first().click();
 assert.ok((await page.locator('#confirm-text').innerText()).includes('第 16 回合'));
 await page.locator('#confirm [data-variant=quiet]').click();
 await page.getByRole('button',{name:'自由回复'}).click();
 await until('!panel.open&&document.activeElement===draft');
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
 await until('!panel.open');
 await page.locator('#draft').fill('只预览，不要提交');
 await page.locator('#send').click();
 await page.locator('#confirm [data-variant=quiet]').click();
 assert.equal(await page.locator('#draft').inputValue(),'只预览，不要提交');
 assert.equal(await page.evaluate("api('state').then(s=>s.session.count)"),16);
 await page.locator('[data-run=":continue"]').click();
 assert.ok((await page.locator('#confirm-text').innerText()).includes('第 16 回合'));
 await page.locator('#confirm [data-variant=quiet]').click();
 await page.locator('#resume').click();
 await page.evaluate(log);
 assert.equal(await page.evaluate("$('adv-log').textContent.includes('早安')"),true);
 await page.evaluate("$('adv-latest').click()");
 await until("$('adv').dataset.turn==='16'");
 assert.equal(await clock.innerText(),'9 月 4 日 08:16');
 assert.equal(await page.evaluate("document.body.scrollWidth<=innerWidth"),true);
 await page.evaluate("$('mode').click()");
 await touchViewport(390,844);
 await page.reload();
 await until("api('state').then(state=>state.session?.count===16&&$('pages')&&!pages.textContent.includes('早安')&&$('subtitle').textContent.endsWith('第 16 回合')&&!story.hidden)");
 await page.context().setOffline(true);
 await until('!connected()');
 await page.evaluate("story.scrollTop=0");
 await until("story.scrollTop===0&&$('story-latest')");
 assert.equal(await page.locator('#reviewing').count(),0);
 await page.context().setOffline(false);
 await until("pages.textContent.includes('早安')&&story.scrollTop>0");
 assert.equal(await page.evaluate('document.body.scrollWidth<=innerWidth'),true);
 await page.context().setOffline(true);
 await until('!connected()');
 await page.context().setOffline(false);
 await until('api("state").then(state=>connected()&&state?.session?.count===16)');
 assert.equal(await page.evaluate("document.querySelector('link[rel=manifest]').href.endsWith('/manifest.webmanifest')"),true);
 await page.evaluate('navigator.serviceWorker.ready.then(()=>true)');
 assert.equal(await page.evaluate("caches.keys().then(async keys=>(await (await caches.open(keys[0])).keys()).some(r=>r.url.includes('/api/')))"),false);
 assert.equal(await page.evaluate("caches.match('/adv/replay.js').then(Boolean)"),true);
 assert.equal(await page.evaluate("caches.match('/ui.css').then(Boolean)"),true);
 await touchViewport(844,390);
 await page.evaluate("$('mode').click()");
 await until("$('adv').dataset.ready==='yes'");
 await page.evaluate("openPage('saves')");
 await until("document.querySelector('#scenes button:not(:disabled)')");
 await page.locator('[data-save-page=new]').click();
 await page.evaluate("$('scenes').lastElementChild.click()");
 await until("api('state').then(state=>state.session?.count===0&&!$('adv-empty').hidden&&!draft.disabled)");
 assert.equal(await page.evaluate("$('adv').childElementCount===0&&story.hidden"),true);
 await page.evaluate("document.querySelector('[data-run=\":continue\"]').click()");
 await until("api('state').then(state=>state?.session?.count===1&&$('adv').dataset.turn==='1'&&!draft.disabled)");
 await page.locator('#mode').click();
 await touchViewport(390,844);
 await checkSubmissionAndTarget(page,until,desktop);
 await page.evaluate("openPage('settings');$('logout').click()");
 await page.locator('#confirm [data-variant=quiet]').click();
 assert.equal(await page.evaluate("connected()&&panel.open&&!$('settings').hidden"),true);
 await page.locator('#logout').click();
 await page.locator('#accept').click();
 await until("!connected()&&!$('draft').value&&!$('adv').childElementCount");
 assert.equal(await page.evaluate("$('adv').childElementCount===0&&!$('draft').value"),true);
 assert.equal(await page.evaluate("fetch('/api/state').then(r=>r.status)"),401);

 await until("document.querySelector('#pages .intro')?.textContent.includes('配对链接')");
 assert.equal(await page.evaluate("$('notice').hidden&&$('composer').hidden"),true);
 await desktop(1440,900);
 assert.equal(await page.evaluate("document.body.scrollWidth<=innerWidth"),true);
 // Preference storage can be refused even when the static UI loads normally.
 await page.addInitScript(()=>{
  Object.defineProperty(window,'localStorage',{get(){throw new DOMException('Storage blocked','SecurityError')}});
 });
 await page.reload();
 await until("document.querySelector('#pages .intro')?.textContent.includes('配对链接')");
 await page.evaluate("openPage('settings')");
 assert.ok((await page.locator('#settings').innerText()).includes('仅在当前页面生效'));
 await page.locator('#size').selectOption('20');
 assert.equal(await page.evaluate("getComputedStyle($('pages')).fontSize"),'20px');
 await page.locator('#panel [data-action=close]').click();

 // The independent preview must render the same controls without the Web service.
 const tour=await preview({scene:'la-soleil-sunday'});
 try {
  await page.goto(tour.url);
  await until("document.querySelector('#adv .adv-bg')?.naturalWidth>0");
  assert.equal(await page.evaluate("new URL(document.querySelector('.adv-bg').src).pathname"),'/assets/living-dawn.png');
  assert.equal(await clock.count(),0);
  await page.evaluate("document.querySelector('[data-action=advance]').click()");
  await until("$('adv').dataset.complete==='true'");
  await page.evaluate("document.querySelector('[data-action=advance]').click()");
  await until("$('adv').dataset.index==='1'");
  await page.keyboard.press('ArrowLeft');
  assert.equal(await page.evaluate("$('adv').dataset.index==='0'&&$('adv').dataset.complete==='true'"),true);
  assert.equal(await page.evaluate("navigator.serviceWorker.getRegistrations().then(r=>r.length)"),0);
  assert.deepEqual(errors.pageErrors,[]);
 } finally {
  tour.server.close();
 }
}

async function checkSubmissionAndTarget(page: Page,until: WaitForState,desktop: BrowserSession['setViewport']) {
 // Commit on the host, then lose just the acceptance response. Even if the SSE
 // notification arrives first, the matching draft must be reconciled exactly once.
 let accepted;
 await page.route('**/api/command',async route=>{
  const response=await route.fetch();
  accepted=response.status();
  await route.abort('failed');
 },{times:1});
 await page.locator('#draft').fill('这条消息只发送一次。');
 await page.locator('#send').click();
 await until("api('state').then(s=>s.session.count===2&&!s.active&&!draft.disabled&&draft.value==='')");
 assert.equal(accepted,202);
 assert.equal(await page.evaluate("pages.textContent.split('这条消息只发送一次。').length"),2);
 assert.equal(await page.locator('#send').isDisabled(),true);
 await desktop(1440,900);
 await checkReadingTargets(page,until);
 // The same paired browser can have multiple tabs. A stale dialog must never
 // change the role on a newly selected save.
 await page.evaluate("openPage('ideas')");
 await page.locator('#hint').fill('旧存档方向');
 await page.locator('#panel [data-action=close]').click();
 await until('!panel.open');
 await page.evaluate("openPage('player')");
 await page.locator('#character').fill('仅供旧存档使用');
 const [other]=await Promise.all([page.waitForEvent('popup'),page.evaluate(()=>{window.open('/','_blank')})]);
 try {
  await other.locator('#composer [data-page=saves]').click();
  await other.locator('[data-save-page=new]').click();
  await other.locator('#scenes button').last().click();
  await page.bringToFront();
  await until("!panel.open&&$('subtitle').textContent.endsWith('第 0 回合')&&!draft.disabled");
  assert.equal(await page.locator('#character').inputValue(),'');
  assert.equal(await page.locator('#hint').inputValue(),'');
  assert.equal(await page.locator('#switch').isDisabled(),true);
 } finally { await other.close() }
}

async function checkReadingTargets(page: Page,until: WaitForState) {
 const button=(selector:string)=>page.locator(selector);
 const close=async()=>{
  await button('#panel [data-action=close]').click();
  await until('!panel.open');
 };
 const warnsOnLeave=()=>page.evaluate(()=>{
  const e=new Event('beforeunload',{cancelable:true});
  window.dispatchEvent(e);
  return e.defaultPrevented;
 });
 await button('#draft').fill('[走到门口看看]');
 await button('#send').click();
 await until("$('turn-3')&&!draft.disabled&&draft.value===''");
 assert.equal(await button('#turn-3 .player-action').textContent(),'走到门口看看');
 assert.ok(await page.evaluate(`api('state').then(s=>api('export',null,{'X-Version':s.version}))
   .then(b=>b.text()).then(text=>text.includes('[走到门口看看]'))`));
 // A text scroll changes only the viewport. It never selects a fork target.
 const footer=await button('#composer').boundingBox();
 await page.evaluate("story.scrollTop=Math.max(0,story.scrollTop-30)");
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
 await until("$('adv').dataset.page==='3-input-0'&&$('adv').dataset.complete==='true'");
 assert.equal(await button('#adv .adv-line').textContent(),'走到门口看看');
 await button('[data-action=history]').click();
 assert.equal(await button('#adv-log [data-kind=action]').textContent(),'你的动作走到门口看看');
 await button('#adv-log [data-page-index="0"]').click();
 await button('#reply').click();
 await button('#draft').fill('接续最新');
 await button('#send').click();
 await button('#confirm #accept').click();
 await until("$('turn-4')&&!draft.disabled&&draft.value===''");
 assert.equal(await page.locator('#adv').getAttribute('data-page'),'4-input-0');
 assert.equal(await page.locator('#adv .adv-line').innerText(),'接续最新');
 assert.equal(await page.evaluate("api('state').then(s=>s.session.count)"),4);
 await button('#mode').click();
 assert.equal(await warnsOnLeave(),false);
 await button('#composer [data-page=ideas]').click();
 await button('#hint').fill('一起散步');
 assert.equal(await warnsOnLeave(),true);
 await button('#suggest').click();
 await until("!draft.disabled&&$('hint').value===''&&document.querySelector('#options button:enabled')");
 assert.equal(await warnsOnLeave(),false);
 await close();
 await page.evaluate("openPage('settings')");
 await button('#retry-image').click();
 assert.ok((await button('#confirm-text').innerText()).includes('第 4 回合'));
 await button('#confirm [data-variant=quiet]').click();
 await close();
 await button('#composer [data-page=ideas]').click();
 await button('#options button:first-child').first().click();
 await until("!panel.open&&$('turn-5')&&!draft.disabled");
}
