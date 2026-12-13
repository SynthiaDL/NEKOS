'use strict';
const $=id=>document.getElementById(id);
const panel=$('panel'), draft=$('draft'), story=$('story'), pages=$('pages');
const titles={home:'NEKOS',ideas:'建议',saves:'存档',player:'角色',settings:'设置',debug:'调试 · 含剧透',result:'命令结果'};
let state, stream, page, online=false, pending=false, before=0, loading=false, syncing=false, again=false, started;
const drafts=new Map();
let submitted=null, loadingHistory=false;
let token=location.hash.slice(1);
history.replaceState(null,'','/');
function node(name,text,cls){
 const el=document.createElement(name);
 if(text!=null) el.textContent=text;
 if(cls) el.className=cls;
 return el;
}
function button(parent,text,click){
 const el=node('button',text);
 el.onclick=click;
 parent.append(el);
 return el;
}
function warn(message=''){
 $('notice').hidden=!message;
 $('notice').textContent=message;
 $('warning').textContent=message;
}
function controls(){
 const locked=pending||!!submitted||!!state?.active||loadingHistory;
 draft.disabled=locked;
 const busy=locked||!online;
 document.querySelectorAll('[data-run],#send,#suggest,#fork,#switch,#inspect,#views button,#options button,#list button,#scenes button').forEach(b=>b.disabled=busy);
 $('link').textContent=online?'已连接':state?'已断开':'未连接';
 $('link').dataset.ok=online;
 $('connection').textContent=location.host+' · '+$('link').textContent;
 $('progress').hidden=!state?.active;
 $('cancel').hidden=!state?.active?.cancel;
 $('export').disabled=!state?.session||!online;
}
function tick(){
 if(state?.active) $('phase').textContent=state.active.phase+' · '+Math.floor((Date.now()-started)/1000)+' 秒';
}
setInterval(tick,1000);
function clear(){
 stream?.close();stream=null;
 state=null;submitted=null;online=false;before=0;
 panel.close();pages.replaceChildren();drafts.clear();
 for(const id of ['draft','hint','character','turn']) $(id).value='';
 for(const id of ['summary','raw','answer','options','list','scenes','current']) $(id).replaceChildren();
 $('subtitle').textContent='随身故事';
 controls();
}
async function api(path,body,headers={}){
 const response=await fetch('/api/'+path,{cache:'no-store',headers:body?{'Content-Type':'application/json'}:headers,
 method:body?'POST':'GET',body:body?JSON.stringify(body):undefined,signal:AbortSignal.timeout(15000)});
 if(response.status===401) clear();
 if(response.status===409) sync();
 if(response.ok&&path==='export') return response.blob();
 const data=await response.json().catch(()=>({error:'请求失败 '+response.status}));
 if(!response.ok) throw Error(data.error);
 return data;
}
function intro(message,paired){
 const box=node('div',null,'intro'),icon=node('img');
 icon.src='/192.png';icon.alt='';
 box.append(icon,node('h3','NEKOS'),node('p',message));
 if(paired) button(box,'选择场景或存档',()=>openPage('saves')).className='primary';
 pages.replaceChildren(box);
}
function fetchHistory(version,end){
 return api('history',null,{'X-Before':end,'X-Version':version});
}
function renderHistory(data,reset,append=false){
 const fragment=document.createDocumentFragment();
 if(data.opening&&!append)fragment.append(node('p',data.opening));
 for(const row of append?data.turns.slice(-1):data.turns){
  if(row.input)fragment.append(node('p',row.input,'input'));
  fragment.append(node('time','第 '+row.turn+' 回合 · '+row.time),node('p',row.body));
 }
 const height=story.scrollHeight;
 if(append){
  const follow=height-story.clientHeight-story.scrollTop<100;
  pages.append(fragment);
  if(follow)story.scrollTop=story.scrollHeight;
  return;
 }
 if(reset) pages.replaceChildren();
 pages.prepend(fragment);
 before=data.before;
 story.scrollTop=reset?story.scrollHeight:story.scrollTop+story.scrollHeight-height;
}
story.onscroll=async()=>{
 if(loading||!before||story.scrollTop>80||syncing)return;
 loading=true;
 const previous=state;
 try{
  const data=await fetchHistory(previous.version,before);
  if(previous.version===state?.version)renderHistory(data,false);
 }catch(e){warn(e.message)}finally{loading=false}
};
function ideas(){
 $('options').replaceChildren();
 state?.session?.options?.forEach((item,i)=>{
  const row=node('div',null,'row');
  button(row,'直接发送',()=>run(':choose '+(i+1)));
  button(row,'编辑',()=>run(':choose --edit '+(i+1)));
  $('options').append(node('p',item.input),node('small',item.note),row);
 });
}
async function sync(fallbackError=''){
 if(typeof fallbackError!=='string')fallbackError='';
 if(syncing){again=true;return}
 syncing=true;
 try{
  const next=await api('state');
  const previous=state;
  const s=next.session, switched=previous?.session?.id!==s?.id;
  let historyData;
  if(s&&(switched||previous.session.count!==s.count)){
   loadingHistory=true;controls();
   historyData=await fetchHistory(next.version,s.count);
   if(state!==previous)return;
  }
  if(submitted&&submitted.version!==next.version){
   if(next.last.id===submitted.id&&next.last.status==='completed')draft.value='';
   submitted=null;
  }
  if(!online)warn();
  online=true;
  state=next;
  if(next.active)started=Date.now()-next.active.seconds*1000;
  tick();controls();
  if(previous?.version!==next.version){
   if(switched){
    if(previous)drafts.set(previous.session?.id,draft.value);
    draft.value=drafts.get(s?.id)||'';
    before=0;
   }
   $('subtitle').textContent=s?(s.scene||'自由故事')+' · 第 '+s.count+' 回合':'尚未选择存档';
   $('current').textContent='当前角色 · '+(s?.player||'未选择');
   $('branch').hidden=!s;
   $('turn').value=s?.count??'';
   $('turn').max=s?.count??0;
   ideas();
   warn(next.last.notice);
   if(historyData)renderHistory(historyData,true,!switched&&previous.session.count+1===s.count);
   if(!s)intro('从一段新的故事开始，或接着上次阅读。',true);
  }
  if(!stream||stream.readyState===EventSource.CLOSED){
   stream=new EventSource('/api/events');
   stream.onmessage=()=>sync();
   stream.onerror=()=>{online=false;controls();sync()};
  }
 }catch(e){
  online=false;
  if(!state)intro('请连接同一 Wi-Fi，扫描电脑终端二维码。');
  warn(state?'连接中断，正在重新连接…':(fallbackError||e.message));
 }finally{loadingHistory=false;syncing=false;controls();if(again){again=false;sync()}}
}
async function connect(){
 let pairError='';
 if(token){
  try{await api('pair',{token})}catch(e){pairError=e.message}finally{token=null}
 }
 await sync(pairError);
}
setInterval(()=>{if(!online||submitted||state?.active||stream?.readyState!==EventSource.OPEN)sync()},5000);
window.ononline=()=>sync();
window.onoffline=()=>{online=false;controls()};
document.onvisibilitychange=()=>{if(!document.hidden)sync()};
window.onpageshow=e=>{if(e.persisted)sync()};
function quote(value){return "'"+value.replaceAll("'","'\\''")+"'"}
async function execute(input,debug=false,id=crypto.randomUUID()){
 return api(debug?'debug':'command',{input,version:state.version,id});
}
async function run(input,fromDraft=false){
 if(!input.trim()||draft.disabled||!online)return;
 pending=true;controls();warn();
 let nextPage=null;
 try{
  const id=crypto.randomUUID();
  if(fromDraft)submitted={id,version:state.version};
  const result=await execute(input,false,id);
  if(!result.accepted)submitted=null;
  if(result.accepted){
   if(result.options)openPage('ideas');else panel.close();
   await sync();
  }else if(result.prefill){
   draft.value=result.prefill;panel.close();pending=false;controls();draft.focus();
  }else if(result.scenes||result.saves){
   if(fromDraft&&draft.value===input)draft.value='';
   nextPage=['saves',result];
  }else{
   if(fromDraft&&!result.notice&&draft.value===input)draft.value='';
   openPage('result');
   $('answer').textContent=result.text||'';
   warn(result.notice);
  }
 }catch(e){submitted=null;warn(e.message);sync()}finally{pending=false;controls()}
 if(nextPage)await openPage(nextPage[0],nextPage[1]);
}
async function saves(prefetched=null){
 if(draft.disabled||!online)return;
 const list=$('list'),scenes=$('scenes');
 list.replaceChildren();scenes.replaceChildren();
 pending=true;controls();warn();
 const version=state.version;
 try{
  const a=prefetched?.saves?prefetched:await execute(':session list');
  const b=prefetched?.scenes?prefetched:await execute(':scene list');
  if(version!==state?.version)return;
  for(const s of a.saves){
   const el=button(list,(s.scene||'自由故事')+' · '+s.count+' 回合',()=>run(':session load -- '+quote(s.id)));
   el.append(node('small',s.player+' · '+s.time+' · '+s.id.slice(-8)));
  }
  if(!a.saves.length)list.append(node('small','还没有存档'));
  for(const s of b.scenes)button(scenes,s.title,()=>run(':session new -- '+quote(s.id)));
  button(scenes,'空白开局',()=>run(':session new'));
 }catch(e){warn(e.message)}finally{pending=false;controls()}
}
async function inspect(){
 if(draft.disabled||!online)return;
 const input=$('query').value;
 pending=true;controls();warn();
 $('summary').textContent='查询中…';$('raw').textContent='';
 $('details').open=false;$('details').hidden=true;
 try{
  const res=await execute(input,true);
  if(page!=='debug'||!state)return;
  const raw=res.raw;
  $('summary').textContent=res.notice||(raw?'已读取调试数据，展开查看。':res.text);
  $('details').hidden=!raw;
  if(raw)$('raw').textContent=res.text;
 }catch(e){
  if(page==='debug')$('summary').textContent='';
  warn(e.message);
 }finally{pending=false;controls()}
}
async function openPage(id,prefetched=null){
 page=id;
 $('title').textContent=titles[id];
 $('warning').textContent='';
 for(const s of panel.querySelectorAll('section'))s.hidden=s.id!==id;
 if(!panel.open)panel.showModal();
 panel.scrollTop=0;
 if(id==='ideas')$('ideas').prepend($('progress'));
 if(id==='saves'&&online)await saves(prefetched);
 if(id==='debug'&&online){$('query').value=':debug state';await inspect()}
 controls();
}
panel.onclose=()=>{document.querySelector('footer').prepend($('progress'));page=null;$('raw').textContent=$('summary').textContent=$('answer').textContent=''};
$('close').onclick=()=>panel.close();
$('menu').onclick=()=>openPage('home');
for(const b of document.querySelectorAll('[data-page]'))b.onclick=()=>openPage(b.dataset.page);
for(const b of document.querySelectorAll('[data-run]'))b.onclick=()=>run(b.dataset.run);
$('send').onclick=()=>run(draft.value,true);
$('suggest').onclick=()=>{const h=$('hint').value;run(h.trim()?':options -- '+quote(h):':options')};
$('switch').onclick=()=>{const name=$('character').value.trim();if(name)run(':player -- '+quote(name))};
$('fork').onclick=()=>{if($('turn').reportValidity())run(':fork '+$('turn').value)};
for(const [inputId,btnId] of [['query','inspect'],['character','switch'],['turn','fork']]){
 $(inputId).onkeydown=e=>{if(e.key==='Enter'&&!e.isComposing){e.preventDefault();$(btnId).click()}};
}
$('cancel').onclick=async()=>{
 try{await api('cancel',{id:state.active.id});sync()}catch(e){warn(e.message)}
};
const views={'状态':'state','前情':'context','配置':'config','模型会话':'lanes','消耗与尝试':'attempts','调用详情':'attempt','请求输入':'attempt --input','历史':'history','建议':'options','规划':'planning','背景':'planning background','关系':'planning relationships','戏剧':'drama','抽选':'drama draw','演进':'drama history','规划原文':'planning json','戏剧原文':'drama json','建议原文':'options json'};
for(const [label,cmd] of Object.entries(views))button($('views'),label,()=>{$('query').value=':debug '+cmd;$('inspect').click()});
$('inspect').onclick=()=>inspect();
$('export').onclick=async()=>{
 try{
  const blob=await api('export',null,{'X-Version':state.version});
  const a=node('a');a.href=URL.createObjectURL(blob);a.download='NEKOS-'+state.session.id+'.md';a.click();
  setTimeout(()=>URL.revokeObjectURL(a.href),30000);
 }catch(e){warn(e.message)}
};
$('logout').onclick=async()=>{
 try{await api('logout',{});clear();sync()}catch(e){warn(e.message)}
};
for(const id of ['theme','size']){
 const el=$(id);
 el.value=localStorage.getItem(id)||el.value;
 el.onchange=()=>{
  localStorage.setItem(id,el.value);
  if(id==='size')document.documentElement.style.setProperty('--size',el.value+'px');
  else document.documentElement.style.colorScheme=el.value==='auto'?'light dark':el.value;
 };
 el.onchange();
}
if('serviceWorker' in navigator)navigator.serviceWorker.register('/sw.js');
connect();
