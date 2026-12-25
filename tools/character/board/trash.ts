import fs from 'node:fs'
import path from 'node:path'
import {randomUUID} from 'node:crypto'
import {isDeepStrictEqual as equal} from 'node:util'
import {isPlainObject,requireNonEmptyString as text,requireNonNegInt,requirePositiveInt} from '../contracts/manifest-boundary.ts'
import {readJson,writeJsonAtomic} from '../shared/files.ts'
import type {Library} from './library.ts'
import {sheetTitle} from './protocol.ts'
import type {Records,Recycled,Removal,RemovalPlan,RemovalTarget,Thread,WorkTask} from './protocol.ts'

export type Trash={
  board:string; revision:string; items:Recycled[]
  versions:string[]; spent:string[]; lastVersion:number; lastNote:number
}

const version=/^v[1-9]\d*$/
const uuid=/^[a-f0-9-]{36}$/
function identifier(raw:unknown,re:RegExp){
  if(typeof raw!=='string'||!re.test(raw))throw Error('删除对象编号无效')
  return raw
}
function target(raw:unknown):RemovalTarget{
  if(!isPlainObject(raw)||(raw.kind!=='sheet'&&raw.kind!=='note'&&raw.kind!=='task'))throw Error('删除对象类型无效')
  return {kind:raw.kind,id:identifier(raw.id,raw.kind==='sheet'?version:uuid)}
}
function item(raw:unknown):Recycled {
  if(!isPlainObject(raw)||!Array.isArray(raw.notes)||!Array.isArray(raw.requires)||
    ('erasing' in raw&&raw.erasing!==true))throw Error('回收站记录无效')
  const key=target(raw)
  const notes=raw.notes.map(n=>{
    if(!isPlainObject(n)||typeof n.answered!=='boolean')throw Error('讨论回收记录无效')
    return {id:identifier(n.id,uuid),number:requirePositiveInt(n.number,'讨论编号'),answered:n.answered}
  })
  if(key.kind==='task'&&notes.length||key.kind==='note'&&notes[0]?.id!==key.id)throw Error('关联讨论不匹配')
  return {...key,notes,title:text(raw.title,'回收项目'),time:requireNonNegInt(raw.time,'删除时间'),
    requires:raw.requires.map(k=>identifier(k,version.test(k)?version:uuid)),...(raw.erasing?{erasing:true}:{})}
}
export function loadTrash(root:string,board:string):Trash|undefined{
  const file=path.join(root,'trash.json')
  if(!fs.existsSync(file))return
  const x=readJson(file)
  if(!isPlainObject(x)||x.board!==board||!Array.isArray(x.items)||!Array.isArray(x.spent)||!Array.isArray(x.versions))
    throw Error('回收站与工作台不匹配')
  return {board,revision:identifier(x.revision,uuid),items:x.items.map(item),
    versions:x.versions.map(k=>identifier(k,version)),spent:x.spent.map(k=>identifier(k,uuid)),
    lastVersion:requireNonNegInt(x.lastVersion,'版本上界'),lastNote:requireNonNegInt(x.lastNote,'讨论上界')}
}
export function removedSheet(lib:Library,id:unknown):id is string{
  return typeof id==='string'&&!!lib.trash&&(lib.trash.versions.includes(id)||
    lib.trash.items.some(t=>t.kind==='sheet'&&t.id===id))
}

function noteVersions(n:Thread){
  return [n.mark.image,n.beside,...n.answer?.marks.map(m=>m.image)??[]]
    .flatMap(image=>image?.startsWith('v')?[image.split('-')[0]]:[])
}

type Snapshot={
  lib:Library; revision:string; adopted?:string; tasks:WorkTask[]; notes:Thread[]; records:Records
  busy:(id:string)=>boolean; uses:(sheet:string)=>boolean
}

// Questions are stored in parent-before-child order. A deleted branch cannot
// leave an orphan or cause a future prompt to silently change its parent.
function impact({kind,id}:RemovalTarget,s:Snapshot):Removal{
  const {lib}=s
  const requires=new Set<string>()
  let title:string
  if(kind==='task'){
    const t=s.tasks.find(t=>t.id===id)
    if(!t)throw Error('任务已不存在，请刷新')
    if(t.status==='working'||t.status==='cancelling')throw Error('请先取消任务并等待停止')
    return {kind,id,title:('#'+t.number+' · '+t.goal.slice(0,90)).trim(),notes:[],requires:[]}
  }
  if(kind==='sheet'){
    const selected=lib.sheets.find(v=>v.id===id&&!v.reference)
    if(!selected)throw Error('没有对应的立绘版本')
    if(s.adopted===id)throw Error('这是当前底稿，请先采用另一版')
    if(lib.sheets.filter(v=>!v.reference).length===1)throw Error('请至少保留一幅立绘')
    if(s.uses(id))throw Error('仍有制作、预览或讨论在使用这版，请等待完成或先取消')
    const children=lib.sheets.filter(v=>v.origin?.source===id||v.origin?.direction?.references.some(r=>r.id===id))
    if(children.length)throw Error('仍被 '+children.map(v=>v.id.toUpperCase()).join('、')+' 引用。请先处理这些版本。')
    if(selected.origin)requires.add(selected.origin.source)
    for(const ref of selected.origin?.direction?.references??[])if(version.test(ref.id))requires.add(ref.id)
    title=sheetTitle(selected)
  }else{
    const n=s.notes.find(q=>q.id===id)
    if(!n)throw Error('讨论已不存在，请刷新')
    title=('#'+n.number+' · '+n.text.slice(0,90)).trim()
  }
  const notes:Removal['notes']=[]
  const affected=new Set<string>()
  for(const n of s.notes){
    const images=noteVersions(n)
    if((kind==='note'?n.id===id:images.includes(id))||(n.parent&&affected.has(n.parent))){
      if(s.busy(n.id))throw Error('关联讨论正在请求回复，请先取消或等待完成')
      affected.add(n.id)
      notes.push({id:n.id,number:n.number,answered:!!n.answer})
      if(n.parent&&!affected.has(n.parent))requires.add(n.parent)
      for(const v of images)if(v!==id)requires.add(v)
    }
  }
  return {kind,id,title,notes,requires:[...requires]}
}

export function removalPlan(raw:unknown,s:Snapshot):RemovalPlan{
  const key=target(raw)
  if(!isPlainObject(raw)||raw.revision!==s.revision)throw Error('工作台已变化，请重新确认')
  const action=raw.action
  if(action==='delete')return {...impact(key,s),action,revision:s.revision,
    ...(key.kind==='sheet'?{reading:s.records[key.id]?.id??null}:{})}
  if(action!=='restore'&&action!=='purge')throw Error('操作无效')
  const items=s.lib.trash?.items??[]
  const found=items.find(x=>x.kind===key.kind&&x.id===key.id)
  if(!found)throw Error('回收项目已变化，请刷新')
  const affected=(entry:Recycled)=>[entry.id,...entry.notes.map(n=>n.id)]
  if(action==='restore'){
    if(found.erasing)throw Error('该项目已进入永久清理，请重试清除')
    const needed=new Set(found.requires)
    const parent=items.find(x=>affected(x).some(id=>needed.has(id)))
    if(parent)throw Error('请先恢复「'+parent.title+'」')
  }else{
    const removing=new Set(affected(found))
    const child=items.find(x=>x.requires.some(id=>removing.has(id)))
    if(child)throw Error('回收站中的「'+child.title+'」仍依赖这项内容，请先处理它')
  }
  return {...found,action,revision:s.revision}
}

export function confirmedPlan(raw:unknown,live:RemovalPlan){
  if(!isPlainObject(raw)||raw.confirmed!==true)throw Error('请明确确认本次操作')
  if(!equal(raw.plan,live))throw Error('删除范围已变化，请重新核对')
}

// The ledger is the single publication point. No mutable data supplied by
// the browser is used to resolve a filesystem path.
export function transition(lib:Library,plan:RemovalPlan,erasing=false):Trash{
  const old=lib.trash
  const items=(old?.items??[]).filter(x=>x.kind!==plan.kind||x.id!==plan.id)
  const versions=[...old?.versions??[]],spent=[...old?.spent??[]]
  const {kind,id,title,notes,requires}=plan
  if(plan.action==='delete'||erasing)items.push({kind,id,title,notes,requires,time:Date.now(),...(erasing?{erasing:true}:{})})
  if(plan.action==='purge'&&!erasing){
    if(kind==='sheet')versions.push(id)
    if(kind==='task')spent.push(id)
  }
  return {board:lib.id,revision:randomUUID(),items,versions,spent,
    lastVersion:Math.max(old?.lastVersion??0,kind==='sheet'?Number(id.slice(1)):0),
    lastNote:Math.max(old?.lastNote??0,...notes.map(n=>n.number))}
}
export function publishTrash(root:string,lib:Library,next:Library,trash:Trash){
  if(!equal(loadTrash(root,lib.id),lib.trash))throw Error('其他窗口已更改回收站，请刷新后重试')
  writeJsonAtomic(path.join(root,'trash.json'),trash)
  Object.assign(lib,next)
}
