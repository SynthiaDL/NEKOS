import fs from 'node:fs'
import path from 'node:path'
import { randomUUID } from 'node:crypto'
import { isPlainObject } from '../contracts/manifest-boundary.ts'
import { createJsonOnce, readJson } from '../shared/files.ts'
import { decisions, type Reading, type Records } from './protocol.ts'
import { sourceSheet } from './version-data.ts'
import type { Library } from './library.ts'
import { removedSheet } from './trash.ts'

function reading(value:unknown):Reading {
  if(!isPlainObject(value)||typeof value.decision!=='string'||!Object.hasOwn(decisions,value.decision))
    throw Error('请选择评看意见')
  function field(v:unknown,max:number) {
    if(typeof v!=='string'||v.length>max)throw Error('评看文字无效或过长')
    return v.trim()
  }
  return {pose:field(value.pose,120),expression:field(value.expression,120),
    impression:field(value.impression,2000),decision:value.decision as Reading['decision']}
}

// Independent of the creation brief and adoption log. Each edit supersedes
// exactly the record that was displayed for this version.
export function recordBook(root:string,lib:Library) {
  const dir=path.join(root,'readings')
  const latest:Records={}
  let count=0
  function append(raw:unknown,save:boolean) {
    if(!isPlainObject(raw)||raw.board!==lib.id)throw Error('评看记录与工作台不符')
    if(!save&&removedSheet(lib,raw.sheet)){count++;return}
    const sheet=sourceSheet(lib,raw.sheet).id
    if(raw.previous!==(latest[sheet]?.id??null))throw Error('这版的评看记录已更新，请重新打开核对')
    const id=save?randomUUID():raw.id,time=save?Date.now():raw.time
    if(typeof id!=='string'||!/^[\da-f-]{36}$/.test(id)||typeof time!=='number'||!Number.isSafeInteger(time))
      throw Error('评看记录格式错误')
    const entry={...reading(raw),sheet,id,time}
    if(save)createJsonOnce(path.join(dir,(count+1)+'.json'),{...entry,board:lib.id,previous:raw.previous})
    latest[sheet]=entry
    count++
  }
  if(fs.existsSync(dir)){
    const names=fs.readdirSync(dir).filter(f=>/^\d+\.json$/.test(f)).sort((a,b)=>parseInt(a)-parseInt(b))
    for(const f of names){
      if(f!==(count+1)+'.json')throw Error('评看记录编号不连续')
      append(readJson(path.join(dir,f)),false)
    }
  }
  return {
    state:()=>({records:Object.fromEntries(Object.entries(latest).filter(([key])=>Object.hasOwn(lib.images,key))),recordRevision:count}),
    save(input:unknown) {
      if(!isPlainObject(input))throw Error('缺少评看记录')
      append({...input,board:lib.id},true)
    }
  }
}
