import fs from 'node:fs'
import path from 'node:path'
import { randomUUID } from 'node:crypto'
import { isDeepStrictEqual as equal } from 'node:util'
import type { RoleRunner } from '../agent/runner.ts'
import { isPlainObject, requireNonEmptyString as text, resolveSafeRelativePath } from '../contracts/manifest-boundary.ts'
import { renderViews } from '../design/adv.ts'
import { fileCopy } from '../design/preview.ts'
import { createJsonOnce, readJson, sameFile } from '../shared/files.ts'
import { addEdition, directPicture, editionRoot, nextVersion, openLibrary, picture, prepareSheet, renameSheet, sceneOf, type Library } from './library.ts'
import { threads } from './notes.ts'
import { confirmedPlan, publishTrash, removalPlan, removedSheet, transition, type Trash } from './trash.ts'
import { cleanup, previousTasks } from './cleanup.ts'
import type {boardReplies} from './codex.ts'
import { captureOf, directFrame, mixOf, paintRequest, readOrigin, sourceSheet, type PaintRequest } from './version-data.ts'
import { assertLayers, commission, gimpExports, limitsFor, master, renderLayers, runArtist, verifyArt, type Artwork, type LayerRenderer } from './paint.ts'
import { recordBook } from './records.ts'
import { frameDelta } from '../image/pixels.ts'
import { decodePng } from '../image/png.ts'
import { artworkBounds } from '../image/alpha.ts'
import { savedDirect, type Adoption, type ArtworkOrigin, type Origin, type WorkTask, type Work } from './protocol.ts'

type Dependencies = { runner:'codex' | RoleRunner; render:LayerRenderer; views:typeof renderViews }
const local = {runner:'codex',render:renderLayers,views:renderViews} as const

function selections(root:string,lib:Library): Adoption[] {
  const folder=path.join(root,'adoptions')
  if (!fs.existsSync(folder)) return []
  const names=fs.readdirSync(folder).filter(s=>/^\d+\.json$/.test(s)).sort((a,b)=>parseInt(a)-parseInt(b))
  return names.map((name,index)=>{
    const item=readJson(path.join(folder,name))
    if (!isPlainObject(item) || name!==(index+1)+'.json' || item.board!==lib.id ||
        typeof item.time!=='number') throw Error('采用记录不匹配')
    return {id:text(item.id,'采用编号'),time:item.time,sheet:removedSheet(lib,item.sheet)?item.sheet:sourceSheet(lib,item.sheet).id}
  })
}

async function publish(root:string,lib:Library,dir:string,png:string,origin:Origin,xcf:string|undefined,
  signal:AbortSignal, views:typeof renderViews) {
  const stage=path.join(dir,'stage')
  const checked=readOrigin(lib,origin)
  if (xcf) fileCopy(xcf,path.join(stage,'master.xcf'))
  const request=path.join(dir,'commission.txt')
  if(fs.existsSync(request))fileCopy(request,path.join(stage,'commission.txt'))
  checked.capture?.frames.forEach((_,i)=>{
    const relative='direct/'+(i+1)+'.png'
    fileCopy(resolveSafeRelativePath(dir,relative,'直出').absolute,path.join(stage,relative))
  })
  createJsonOnce(path.join(stage,'origin.json'),checked)
  const save=await prepareSheet(png,sceneOf(root,lib,origin.source),views,signal)
  signal.throwIfAborted()
  if(checked.kind==='direct'){
    const file=directPicture(root,lib,checked.source,checked.index)
    if(!sameFile(file,png))throw Error('预览期间直出发生变化，请重新查看')
    const existing=savedDirect(lib.sheets,checked.source,checked.index)
    if(existing){
      if(!sameFile(picture(root,lib,existing.id),png))throw Error('已有副本与直出不符')
      return existing.id
    }
  }
  // Only the board owner assigns numbers. No await between allocation,
  // atomic directory publication and updating the in-memory library.
  const id=nextVersion(lib)
  const name=origin.kind==='direct'?origin.source.toUpperCase()+' 直出 '+origin.index:
    ({trial:'分层试画',generate:'生成稿',mix:'图层组合'})[origin.kind]+' '+id.slice(1)
  const {sheet,images}=save(stage,id,name,false)
  const edition:Library={id:lib.id,name:lib.name,sheets:[sheet],images}
  createJsonOnce(path.join(stage,'library.json'),edition)
  fs.mkdirSync(path.join(root,'editions'),{recursive:true})
  fs.renameSync(stage,path.join(root,'editions',id))
  addEdition(lib,edition,checked)
  return id
}

export async function finishArt(root:string,lib:Library,dir:string,plan:PaintRequest,art:Artwork,
  signal:AbortSignal, deps:Pick<Dependencies,'views'|'render'>=local) {
  const original=picture(root,lib,plan.source)
  const result=await verifyArt(original,art,plan,dir,signal,deps.render)
  const before=decodePng(fs.readFileSync(original)),after=decodePng(fs.readFileSync(result.png))
  const info:Pick<ArtworkOrigin,'source'|'goal'|'scope'|'summary'|'changed'|'direction'|'delta'|'capture'>={
    source:plan.source,goal:plan.goal,scope:plan.scope,summary:art.summary,changed:result.changed}
  if(plan.direction)info.direction=plan.direction
  const receipt=path.join(dir,'capture.json')
  if(plan.mode==='generate'&&fs.existsSync(receipt)) info.capture=captureOf(readJson(receipt))
  if(before.width===after.width&&before.height===after.height){
    const box=frameDelta(before,after).bounds
    let contour=0
    for(let i=3;i<before.rgba.length;i+=4)if((before.rgba[i]>=128)!==(after.rgba[i]>=128))contour++
    if(box)info.delta={bounds:{left:box.left,top:box.top,width:box.right-box.left+1,height:box.bottom-box.top+1},contour}
  }
  const origin:Origin=result.layers?{...info,kind:'trial',layers:result.layers}:{...info,kind:'generate'}
  return publish(root,lib,dir,result.png,origin,result.masterFile,signal,deps.views)
}

// Local import is only for a trusted master. It goes through the same GIMP
// round trip, region checks and preview as a newly submitted trial.
export async function importTrial(root:string,lib:Library,raw:unknown,art:Artwork,signal:AbortSignal) {
  const plan=paintRequest(lib,raw)
  if(plan.mode!=='trial') throw Error('只可导入分层试画')
  const dir=fs.mkdtempSync(path.join(root,'.art-import-'))
  try {
    return await finishArt(root,lib,dir,plan,art,signal,local)
  } finally {
    fs.rmSync(dir,{recursive:true,force:true,maxRetries:3})
  }
}

function combination(root:string, lib:Library, raw:unknown) {
  if (!isPlainObject(raw)) throw Error('缺少组合')
  const {sheet,trial,levels}=mixOf(lib,raw.source,raw.levels)
  const folder=path.join(editionRoot(root,lib,sheet.id),'mixes')
  const file=levels.every(v=>v===100)?picture(root,lib,sheet.id):
    levels.every(v=>v===0)?picture(root,lib,trial.source):path.join(folder,levels.join('-')+'.png')
  return {sheet,trial,levels,file}
}

export function workroom(root:string,lib:Library,overrides:Partial<Dependencies>={},replies?:ReturnType<typeof boardReplies>) {
  const deps={...local,...overrides}
  const history=selections(root,lib)
  let book=recordBook(root,lib)
  const tasks:WorkTask[]=[]
  const past=previousTasks(root,lib)
  let serial=past.length
  const active=new Map<string,{task:WorkTask; refs:string[]; controller:AbortController; done:Promise<void>}>()
  const rendering=new Map<AbortController,{source:string;done:Promise<unknown>}>()
  const previews=new Map<string,{source:string;token:string; snapshot:string}>()
  const snapshots=path.join(root,'work',randomUUID())
  let closed=false
  let nameRevision=randomUUID()
  const revision=()=>nextVersion(lib)+'/'+(history.at(-1)?.id ?? lib.id)+'/'+(lib.trash?.revision??lib.id)+'/'+nameRevision
  function confirm(raw:unknown) {
    if (!isPlainObject(raw) || raw.confirmed!==true || raw.revision!==revision()) throw Error('操作未确认或版本已过期')
    if (closed) throw Error('服务正在关闭')
    return raw
  }
  function status():Work {
    const trash=lib.trash?.items??[]
    const removed=new Set(trash.filter(t=>t.kind==='task').map(t=>t.id))
    const visible=(job:WorkTask)=>!removed.has(job.id)
    return {sheets:lib.sheets,revision:revision(),tasks:tasks.filter(visible),past:past.filter(visible),trash,
      adoptions:history.filter(item=>!removedSheet(lib,item.sheet)),...book.state()}
  }
  function stillCurrent() {
    if (!equal(history,selections(root,lib))) throw Error('已有其他采用记录，请重新启动工作台')
  }
  function previewRemoval(input:unknown){
    if(closed)throw Error('服务正在关闭')
    stillCurrent()
    const state=status()
    return removalPlan(input,{lib,revision:state.revision,adopted:history.at(-1)?.sheet,
      notes:threads(root,lib),tasks:[...state.past,...state.tasks],records:state.records,
      busy:id=>!!replies?.busy(id),
      uses:id=>!!replies?.uses(id)||[...active.values()].some(v=>v.task.source===id||v.refs.includes(id))||
        [...rendering.values()].some(v=>v.source===id)})
  }
  function commitTrash(next:Trash){
    const loaded=openLibrary(root,next)
    if(loaded.id!==lib.id||nextVersion(loaded)!==nextVersion(lib))throw Error('版本库已变化，请重启工作台')
    threads(root,loaded)
    const current=history.at(-1)
    if(current)sourceSheet(loaded,current.sheet)
    for(const [file,receipt] of previews){
      if(!loaded.images[receipt.source]){
        fs.rmSync(receipt.snapshot,{force:true})
        previews.delete(file)
      }
    }
    publishTrash(root,lib,loaded,next)
    book=recordBook(root,lib)
  }
  function remove(input:unknown){
    if(!isPlainObject(input))throw Error('缺少操作确认')
    const plan=previewRemoval(input.plan)
    confirmedPlan(input,plan)
    if(plan.action==='purge'){
      const clear=cleanup(root,lib,plan)
      commitTrash(transition(lib,plan,true))
      try{clear()}catch{throw Error('清理未完成，项目仍在回收站。请检查文件占用后重试。')}
      if(plan.kind==='task'){
        for(const list of [past,tasks]){
          const index=list.findIndex(t=>t.id===plan.id)
          if(index>=0)list.splice(index,1)
        }
      }
    }
    commitTrash(transition(lib,plan))
    return status()
  }
  function adopt(input:unknown) {
    const data=confirm(input)
    const target=sourceSheet(lib,data.source)
    stillCurrent()
    if (history.at(-1)?.sheet===target.id) throw Error('已经是当前稿')
    const file=picture(root,lib,target.id)
    if (target.views.length>1 && !sameFile(file,path.join(editionRoot(root,lib,target.id),'preview',target.id,
        'originals',target.id+'.png'))) throw Error('版本内容变化，不能采用')
    const item={id:randomUUID(),sheet:target.id,time:Date.now()}
    createJsonOnce(path.join(root,'adoptions',history.length+1+'.json'),{...item,board:lib.id})
    history.push(item)
    return status()
  }

  function start(input:unknown) {
    const data=confirm(input)
    const plan=data.mode==='mix' ? null : paintRequest(lib,data)
    const combo=plan ? null : combination(root,lib,data)
    const source=sourceSheet(lib,data.source).id
    const prepared=plan?commission(lib,plan):undefined
    if(plan&&'previewText' in data&&data.previewText!==prepared?.prompt)throw Error('委托内容已变化，请重新确认')
    if (plan) limitsFor(picture(root,lib,source),plan.scope)
    const shown=combo && previews.get(combo.file)
    if (combo && (!shown || data.preview !== shown.token ||
        combo.levels.every(v=>v===100) || combo.levels.every(v=>v===0) ||
        !sameFile(combo.file,shown.snapshot)))
      throw Error('组合预览已失效，请重新调节后再保存')
    if (typeof data.request!=='string' || !/^[a-f0-9-]{36}$/.test(data.request)) throw Error('缺少本次请求编号')
    if(lib.trash?.spent.includes(data.request))throw Error('此任务编号已经使用')
    const dir=path.join(root,'work',data.request)
    fs.mkdirSync(path.dirname(dir),{recursive:true})
    fs.mkdirSync(dir)
    const controller=new AbortController()
    const {signal}=controller
    const job: WorkTask = {id:data.request,number:++serial,source,mode:plan?.mode??'mix',
      goal:plan?.goal??combo!.levels.join('% / ')+'%',status:'working',message:'准备副本'}
    createJsonOnce(path.join(dir,'request.json'),{board:lib.id,plan:plan??{source,levels:combo!.levels},time:Date.now()})
    tasks.push(job)
    async function run(){
      try {
        let version:string
        if (plan) {
          job.message=plan.mode==='trial'?'Codex 正在 GIMP 中试画':'Codex 正在生成候选'
          const result=await runArtist(root,lib,plan,dir,signal,deps.runner,prepared)
          signal.throwIfAborted()
          job.message='核对交稿并准备预览'
          version=await finishArt(root,lib,dir,plan,result,signal,deps)
        } else {
          const {trial,levels}=combo!
          const selected=path.join(dir,'selection.png')
          fileCopy(shown!.snapshot,selected)
          const changed=limitsFor(picture(root,lib,trial.source),trial.scope)(selected)
          job.message='正在保存组合和实机预览'
          version=await publish(root,lib,dir,selected,{kind:'mix',source,levels,scope:trial.scope,goal:trial.goal,
            summary:'保留试画效果组合',changed},undefined,signal,deps.views)
        }
        Object.assign(job,{status:'ready',result:version,message:'新版本已保存'})
      } catch(error) {
        console.error('工作台制作',job.id,error instanceof Error?error.message:'未完成')
        job.status=signal.aborted?'cancelled':'failed'
        job.message=signal.aborted?'已取消，原稿已保留。':'任务失败，原稿已保留。请检查配置和本地工作记录。'
      }
    }
    const done=run().finally(()=>{
      active.delete(job.id)
      try{createJsonOnce(path.join(dir,'task.json'),job)}
      catch{console.error('未能保存任务状态',job.id)}
    })
    active.set(job.id,{task:job,refs:plan?.refs??[],controller,done})
    return status()
  }

  async function renderFor<T>(source:string,signal:AbortSignal,run:(stop:AbortSignal)=>Promise<T>){
    const controller=new AbortController()
    const done=run(AbortSignal.any([signal,controller.signal]))
    rendering.set(controller,{source,done})
    try { return await done }
    finally { rendering.delete(controller) }
  }
  async function mix(raw:unknown,signal:AbortSignal){
    if (closed) throw Error('服务正在关闭')
    const {sheet,trial,levels,file}=combination(root,lib,raw)
    if (!fs.existsSync(file)) {
      await renderFor(sheet.id,signal,async stop=>{
        const dir=fs.mkdtempSync(path.join(root,'.art-mix-'))
        try {
          const layers=await deps.render(master(root,lib,sheet.id),dir,levels,stop)
          stop.throwIfAborted()
          assertLayers(trial.layers,layers)
          const base=picture(root,lib,trial.source)
          const result=gimpExports(base,dir)(path.join(dir,'result.png'),'result')
          limitsFor(base,trial.scope)(result)
          fs.mkdirSync(path.dirname(file),{recursive:true})
          if (!fs.existsSync(file)) fs.renameSync(result,file)
        } finally {
          fs.rmSync(dir,{recursive:true,force:true,maxRetries:3})
        }
      })
    }
    signal.throwIfAborted()
    if (closed) throw Error('服务正在关闭')
    limitsFor(picture(root,lib,trial.source),trial.scope)(file)
    return show(sheet.id,file)
  }
  function show(source:string,file:string){
    if(closed)throw Error('服务正在关闭')
    // Overlapping requests can finish out of order. Bind each receipt to the exact
    // displayed bytes without keeping full-resolution PNGs in server memory.
    let shown=previews.get(file)
    if (!shown || !sameFile(file,shown.snapshot)) {
      const token=randomUUID()
      const snapshot=fileCopy(file,path.join(snapshots,token+'.png'))
      if (shown) fs.rmSync(shown.snapshot,{force:true})
      shown={source,token,snapshot}
      previews.set(file,shown)
    }
    return {token:shown.token,file,bytes:fs.readFileSync(shown.snapshot)}
  }
  async function saveDirect(input:unknown,signal:AbortSignal){
    const data=confirm(input)
    const source=sourceSheet(lib,data.source)
    const index=data.index
    if(typeof index!=='number')throw Error('请选择直出图')
    const frame=directFrame(source,index)
    const file=directPicture(root,lib,source.id,index)
    const shown=previews.get(file)
    if(!shown||data.preview!==shown.token||!sameFile(file,shown.snapshot))
      throw Error('直出预览已过期，请重新查看')
    const drawing=decodePng(fs.readFileSync(shown.snapshot))
    if(frame.width!==drawing.width||frame.height!==drawing.height)throw Error('直出尺寸变化')
    artworkBounds(drawing)
    const existing=savedDirect(lib.sheets,source.id,index)
    if(existing){
      if(!sameFile(picture(root,lib,existing.id),shown.snapshot))throw Error('已有副本与直出不符')
      return {id:existing.id,work:status()}
    }
    const id=await renderFor(source.id,signal,async stop=>{
      const dir=fs.mkdtempSync(path.join(root,'.art-direct-'))
      try {
        const copy=fileCopy(shown.snapshot,path.join(dir,'selected.png'))
        return await publish(root,lib,dir,copy,{kind:'direct',source:source.id,index},undefined,stop,deps.views)
      } finally {
        fs.rmSync(dir,{recursive:true,force:true,maxRetries:3})
      }
    })
    return {id,work:status()}
  }
  return {
    status, start, adopt, mix, previewRemoval, remove, saveDirect,
    previewDirect:(id:string,index:number)=>show(id,directPicture(root,lib,id,index)),
    rename(input:unknown) {
      const data=confirm(input)
      if(renameSheet(root,lib,data.id,data.previous,data.name))nameRevision=randomUUID()
      return status()
    },
    preview(input:unknown) {
      const plan=paintRequest(lib,input)
      limitsFor(picture(root,lib,plan.source),plan.scope)
      return {prompt:commission(lib,plan).prompt}
    },
    record(input:unknown) {
      if(closed)throw Error('服务正在关闭')
      book.save(input)
      return status()
    },
    cancel(id:unknown) {
      const job=typeof id==='string' && active.get(id)
      if (!job || job.task.status!=='working') throw Error('没有对应的制作任务')
      job.task.status='cancelling'
      job.task.message='正在取消'
      job.controller.abort()
    },
    async close(){
      closed=true
      const jobs=[...active.values()]
      for (const job of jobs) job.controller.abort()
      for (const controller of rendering.keys()) controller.abort()
      await Promise.allSettled([...jobs.map(job=>job.done),...[...rendering.values()].map(r=>r.done)])
      if (previews.size) {
        fs.rmSync(snapshots,{recursive:true,force:true,maxRetries:3})
        previews.clear()
      }
    },
  }
}
