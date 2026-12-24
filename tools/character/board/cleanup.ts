import fs from 'node:fs'
import path from 'node:path'
import {isPlainObject} from '../contracts/manifest-boundary.ts'
import {readJson,writeJsonAtomic} from '../shared/files.ts'
import type {Library} from './library.ts'
import type {RemovalPlan,WorkTask} from './protocol.ts'

const requestId=/^[a-f0-9-]{36}$/

// Workspaces created before task receipts existed still have their immutable
// requests. Never infer success or a result version from a matching prompt.
export function previousTasks(root:string,lib:Library):WorkTask[]{
  const dir=path.join(root,'work')
  if(!fs.existsSync(dir))return []
  const rows:{time:number;task:WorkTask}[]=[]
  for(const item of fs.readdirSync(dir,{withFileTypes:true})){
    const id=item.name
    if(!item.isDirectory()||!requestId.test(id))continue
    const folder=path.join(dir,id),file=path.join(folder,'request.json')
    if(!fs.existsSync(file))continue
    const raw=readJson(file)
    if(!isPlainObject(raw)||raw.board!==lib.id||!isPlainObject(raw.plan)||typeof raw.time!=='number')continue
    const {mode,goal,source,levels}=raw.plan
    if(typeof source!=='string'||!/^v[1-9]\d*$/.test(source))continue
    const mix=Array.isArray(levels)&&levels.every(v=>typeof v==='number')
    if(!mix&&((mode!=='trial'&&mode!=='generate')||typeof goal!=='string'))continue
    const task:WorkTask={id,number:0,source,mode:mode==='trial'||mode==='generate'?mode:'mix',
      goal:typeof goal==='string'?goal:'图层组合',status:'archived',message:'历史任务，未记录完成状态'}
    const receipt=path.join(folder,'task.json')
    if(fs.existsSync(receipt)){
      const r=readJson(receipt)
      if(!isPlainObject(r)||r.id!==id||r.source!==source||typeof r.message!=='string'||
          !['ready','cancelled','failed'].includes(String(r.status))||
          (r.status==='ready'&&(typeof r.result!=='string'||!/^v[1-9]\d*$/.test(r.result))))
        throw Error('历史任务回执无效')
      task.status=r.status as WorkTask['status']
      task.message=r.message
      if(r.status==='ready')task.result=String(r.result)
    }
    rows.push({task,time:raw.time})
  }
  return rows.sort((a,b)=>a.time-b.time||a.task.id.localeCompare(b.task.id))
    .map(({task},i)=>({...task,number:i+1}))
}

// Resolve only host-owned names, and reject links at each component before
// touching anything. A missing path is harmless when retrying a cleanup.
function inside(root:string,...parts:string[]){
  let dir=root
  for(const part of parts){
    if(!/^[a-zA-Z0-9_-]+(?:\.[a-z0-9]+)*$/.test(part))throw Error('工作台路径无效')
    dir=path.join(dir,part)
    const stat=fs.lstatSync(dir,{throwIfNoEntry:false})
    if(stat&&(stat.isSymbolicLink()||fs.realpathSync(dir)!==dir))throw Error('拒绝清理链接或工作台外的文件')
  }
  return dir
}

// Build and verify the entire deletion list before the irreversible phase.
// The ledger keeps the item in the bin until every file is gone.
export function cleanup(root:string,lib:Library,plan:RemovalPlan){
  if(plan.action!=='purge')throw Error('缺少清理确认')
  const base=fs.realpathSync(root)
  const files=new Set<string>(),folders=new Set<string>()
  const updates=new Map<string,unknown>()
  const pathOf=(...parts:string[])=>inside(base,...parts)
  const clearDir=(...parts:string[])=>{
    const dir=pathOf(...parts)
    if(fs.existsSync(dir)){
      if(!fs.lstatSync(dir).isDirectory())throw Error('清理对象不是普通目录')
      folders.add(dir)
    }
  }
  const {id}=plan
  if(plan.kind==='task'){
    const request=pathOf('work',id,'request.json')
    if(fs.existsSync(request)){
      const r=readJson(request)
      if(!isPlainObject(r)||r.board!==lib.id)throw Error('任务与工作台不符')
    }else if(!lib.trash?.items.some(t=>t.kind==='task'&&t.id===id&&t.erasing))throw Error('找不到任务请求')
    clearDir('work',id)
  }
  if(plan.kind==='sheet'){
    const catalog=pathOf('library.json')
    const doc=readJson(catalog) as Library
    const original=doc.sheets.find(s=>s.id===id)
    if(original){
      if(original.reference)throw Error('不能清除参考图')
      const keys=new Set(original.views)
      if(doc.sheets.some(s=>s.id!==id&&s.views.some(v=>keys.has(v))))throw Error('原画被其他版本使用')
      for(const key of keys){
        if(key!==id&&![1,2,3,4].some(v=>key===id+'-'+v))throw Error('原画编号不匹配')
        files.add(pathOf('images',key+'.png'))
        delete doc.images[key]
      }
      clearDir('preview',id)
      doc.sheets=doc.sheets.filter(s=>s.id!==id)
      updates.set(catalog,doc)
    }else{
      const manifest=pathOf('editions',id,'library.json')
      if(fs.existsSync(manifest)){
        const data=readJson(manifest) as Library
        if(data.id!==lib.id||data.sheets.length!==1||data.sheets[0].id!==id)throw Error('版本与工作台不符')
      }else if(!lib.trash?.items.some(t=>t.kind==='sheet'&&t.id===id&&t.erasing))throw Error('找不到版本记录')
      clearDir('editions',id)
    }
    const entries=pathOf('readings')
    if(fs.existsSync(entries))for(const f of fs.readdirSync(entries)){
      if(!/^\d+\.json$/.test(f))continue
      const file=pathOf('readings',f)
      const record=readJson(file)
      if(isPlainObject(record)&&record.board===lib.id&&record.sheet===id)
        updates.set(file,{board:lib.id,sheet:id,removed:true})
    }
  }
  const ids=new Set(plan.notes.map(t=>t.id))
  for(const note of plan.notes){
    const file=pathOf('notes',note.number+'.json')
    if(fs.existsSync(file)){
      const q=readJson(file)
      if(!isPlainObject(q)||q.id!==note.id||q.board!==lib.id)throw Error('讨论编号已变化')
      files.add(file)
    }
    for(const suffix of ['.reply.json','-black.png','-white.png'])files.add(pathOf('notes',note.id+suffix))
  }
  const replies=pathOf('codex')
  if(ids.size&&fs.existsSync(replies))for(const dir of fs.readdirSync(replies)){
    if(!requestId.test(dir))continue
    const request=pathOf('codex',dir,'request.json')
    if(!fs.existsSync(request))continue
    const data=readJson(request)
    if(isPlainObject(data)&&typeof data.id==='string'&&ids.has(data.id))clearDir('codex',dir)
  }
  return ()=>{
    for(const dir of folders)fs.rmSync(dir,{recursive:true,force:true,maxRetries:3})
    for(const file of files)fs.rmSync(file,{force:true})
    for(const [file,data] of updates)writeJsonAtomic(file,data)
  }
}
