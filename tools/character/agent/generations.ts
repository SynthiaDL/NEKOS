import fs from 'node:fs'
import path from 'node:path'
import { decodePng } from '../image/png.ts'
import { createJsonOnce, sameFile } from '../shared/files.ts'

export type GenerationReceipt = { thread:string; calls:number; opened:string[] }

// The source is a verified Codex turn, never a path or session supplied by HTTP.
// Order by first successful import. Unused generations have no import index.
export function collectGenerations(gallery:string,folder:string,receipt:GenerationReceipt) {
  const {thread,calls,opened}=receipt
  if(!/^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/i.test(thread))
    throw Error('生图会话编号无效')
  const valid=(v:string)=>/^[a-zA-Z0-9_-]+\.png$/.test(v)
  if(!opened.every(valid))throw Error('直出文件名无效')
  const source=path.join(gallery,thread)
  const frames:{width:number;height:number;imports:number[]}[]=[]
  const src=fs.lstatSync(source,{throwIfNoEntry:false})
  if(src&&(calls||opened.length)){
    if(!src.isDirectory()||fs.realpathSync(source)!==path.join(fs.realpathSync(gallery),thread))
      throw Error('生图会话目录无效')
    const imports=new Map<string,number[]>()
    opened.forEach((name,i)=>{
      if(!imports.has(name))imports.set(name,[])
      imports.get(name)!.push(i+1)
    })
    const files=fs.readdirSync(source).filter(valid)
    const names=new Set([...imports.keys(),...files])
    for(const name of names){
      const input=path.join(source,name)
      const file=fs.lstatSync(input,{throwIfNoEntry:false})
      if(!file)continue
      if(!file.isFile()||file.nlink!==1||path.dirname(fs.realpathSync(input))!==fs.realpathSync(source))
        throw Error('直出必须是本次会话的普通文件')
      const bytes=fs.readFileSync(input)
      const {width,height}=decodePng(bytes)
      const target=path.join(folder,'direct',(frames.length+1)+'.png')
      fs.mkdirSync(path.dirname(target),{recursive:true})
      fs.writeFileSync(target,bytes,{flag:'wx'})
      if(!sameFile(input,target))throw Error('直出文件已变化')
      frames.push({width,height,imports:imports.get(name)??[]})
    }
  }
  createJsonOnce(path.join(folder,'capture.json'),{calls,frames})
}
