export function comparisonPage(ticket: string, data: { id: string; label: string; images: string[][] }[]) {
  const raw = JSON.stringify(data).replaceAll('<', '\\u003c')
  return `<!doctype html>
<html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src 'self' file:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>立绘选稿 · 双稿对照</title>
<style>
*{box-sizing:border-box}body{background:#f6f4ee;color:#302e2a;margin:0;font:16px/1.6 system-ui,sans-serif}
main{margin:auto;max-width:1720px;padding:clamp(12px,2vw,36px)}h1{font:600 clamp(24px,3vw,36px)/1.4 serif;margin:.1em 0}
p{margin:.2em 0 1em;color:#565e5c;font-size:14px}label,header,nav,footer{display:flex;align-items:center;gap:10px;flex-wrap:wrap}
header{justify-content:space-between;margin:0 0 1em}button,select,textarea{font:inherit;color:inherit;background:white;border:1px solid #c4cbc9;min-height:44px;border-radius:8px;padding:7px 12px;max-width:100%}
button,select{cursor:pointer}button[aria-pressed=true],#save{color:white;background:#175457;border-color:#175457}
button:focus-visible,select:focus-visible,textarea:focus-visible{outline:3px solid #cc8044;outline-offset:2px}
#view{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:12px;margin:16px 0}figure{margin:0;position:relative;min-width:0}
img{display:block;width:100%;max-height:68vh;object-fit:contain;background:#e7e4db;border-radius:8px}
figcaption{display:flex;align-items:center;justify-content:space-between;font-weight:650;margin-bottom:5px}
a{color:#285459;font-weight:400;font-size:14px}
textarea{width:100%;min-height:3.8em;resize:vertical}footer{justify-content:space-between}#msg{color:#155058;font-weight:600}
@media(max-width:740px){#view{grid-template-columns:1fr}nav{gap:5px}button,select{font-size:14px;padding:6px 9px}header{gap:5px}main{padding-bottom:24px}}
</style>
<main><header><h1>立绘选稿</h1><label>对照组<select id="cells"></select></label></header>
<p id="hint">先看两种屏幕上的对白，再看完整画稿与同倍率局部。每组可单独填写意见，导出后交给制作人员复核。</p>
<section><nav id="modes" aria-label="对照画面"></nav>
<div id="view"><figure><figcaption>A<a target="_blank" rel="noopener">查看大图</a></figcaption><img alt="方案 A"></figure>
<figure><figcaption>B<a target="_blank" rel="noopener">查看大图</a></figcaption><img alt="方案 B"></figure></div>
<nav id="votes" aria-label="当前组偏好"></nav>
<label style="margin:12px 0">选择依据<textarea id="note" placeholder="例如动作、画风或神态上的差别"></textarea></label>
<footer><output id="msg" aria-live="polite"></output><button id="save">导出意见</button></footer>
<p>意见只保存在导出的 JSON 文件中。此页面不会修改作品或验收结论。</p></section></main>
<script>
const rows=${raw},ticket='${ticket}',find=id=>document.getElementById(id),cells=find('cells'),note=find('note')
let mode=0
const choices=rows.map(r=>({id:r.id,choice:null,note:''}))
const cur=()=>choices[cells.selectedIndex]
function buttons(id,labels,set){for(const [i,t] of labels.entries()){
 const b=document.createElement('button');b.textContent=t;b.onclick=()=>{set(i);refresh()};find(id).append(b)
}}
const codes=['A','B','tie','uncertain','neither']
function refresh(){
 const current=cur()
 for(const [i,b] of Array.from(find('modes').children).entries())b.setAttribute('aria-pressed',String(mode===i))
 for(const [i,b] of Array.from(find('votes').children).entries())b.setAttribute('aria-pressed',String(codes[i]===current.choice))
 for(const [i,el] of Array.from(document.querySelectorAll('figure')).entries()){
   const url=rows[cells.selectedIndex].images[mode][i]
   el.querySelector('img').src=url;el.querySelector('a').href=url
 }
 note.value=current.note
 find('msg').textContent='已选择 '+choices.filter(x=>x.choice).length+' / '+choices.length+' 组'
}
for(const [i,r] of rows.entries())cells.add(new Option((i+1)+' · '+r.label,String(i)))
cells.onchange=()=>{mode=0;refresh()}
buttons('modes',['桌面短句','桌面长句','手机短句','手机长句','完整原画','局部放大'],i=>mode=i)
buttons('votes',['选择 A','选择 B','平局','难以判断','均不合适'],i=>cur().choice=codes[i])
note.oninput=()=>{cur().note=note.value}
find('save').onclick=()=>{
 if(!choices.some(x=>x.choice)){find('msg').textContent='请先选择至少一组';return}
 const url=URL.createObjectURL(new Blob([JSON.stringify({ticket,choices},null,2)],{type:'application/json'}))
 const a=document.createElement('a');a.href=url;a.download='opinion-'+ticket+'.json';a.click()
 setTimeout(()=>URL.revokeObjectURL(url),3000)
}
if(rows.length)refresh()
else{document.querySelector('section').hidden=true;cells.parentElement.hidden=true;find('hint').textContent='所有画面相同，无需选择。'}
</script></html>`
}
