import fs from 'node:fs'
import path from 'node:path'
import { randomUUID } from 'node:crypto'
import { loadPreview, previewInput } from '../design/brief.ts'
import { renderViews } from '../design/adv.ts'
import { preparePreview, fileCopy } from '../design/preview.ts'
import { decodePng } from '../image/png.ts'
import { createJsonOnce, readJson, writeJsonAtomic } from '../shared/files.ts'
import {
  isPlainObject, requireNonEmptyString as text, resolveSafeRelativePath as relative,
} from '../contracts/manifest-boundary.ts'
import type { Board, Rect, Sheet, Origin } from './protocol.ts'
import { renamedSheet, sheetName, versionName } from './protocol.ts'
import { directFrame, readOrigin, sourceSheet } from './version-data.ts'
import { loadTrash, type Trash } from './trash.ts'

export type Projection = { frame: Rect; boxTop: number; camera: string }
export type ImageInfo = { width: number; height: number; projection?: Projection }
export type Library = Board & { images: Record<string, ImageInfo>; trash?:Trash }

function projection(value: unknown, canvas: ImageInfo, transform: Rect, screen: ImageInfo): Projection {
  if (!isPlainObject(value)) throw Error('缺少实机取景信息')
  const { actorLeft, actorTop, actorWidth, actorHeight, boxTop, camera } = value
  if (value.width !== screen.width || value.height !== screen.height ||
    typeof actorLeft !== 'number' || typeof actorTop !== 'number' ||
    typeof actorWidth !== 'number' || actorWidth <= 0 || typeof actorHeight !== 'number' || actorHeight <= 0 ||
    typeof boxTop !== 'number' || ![actorLeft, actorTop, actorWidth, actorHeight, boxTop].every(Number.isFinite))
    throw Error('实机取景与截图不匹配')
  const sx = actorWidth / canvas.width, sy = actorHeight / canvas.height
  return {
    boxTop, camera: text(camera, '镜头'),
    frame: { left: actorLeft + sx * transform.left, top: actorTop + sy * transform.top,
      width: sx * transform.width, height: sy * transform.height },
  }
}

export function rememberScene(root: string, id: string, input: ReturnType<typeof loadPreview>) {
  const dir = path.join(root, 'preview', id)
  if (!/^(v[1-9]\d*)$/.test(id)) throw Error('预览格无效')
  if(fs.existsSync(path.join(dir,'scene.json')))throw Error('该版本已保存取景资料')
  const { frame, camera, lines, background } = input
  fileCopy(background, path.join(dir, 'scene.png'))
  createJsonOnce(path.join(dir, 'scene.json'), {
    frame, camera, lines, image: 'originals/' + id + '.png', background: 'scene.png',
  })
}

export function editionRoot(root: string, lib: Library, id: string) {
  const sheet = lib.sheets.find(s => s.views.includes(id))
  if (!sheet) throw Error('画面不在当前工作台')
  return sheet.origin ? path.join(root, 'editions', sheet.id) : root
}

export function sceneOf(root: string, lib: Library, id: string) {
  const file = path.join(editionRoot(root,lib,id), 'preview', id, 'scene.json')
  return fs.existsSync(file) ? loadPreview(file) : undefined
}

export async function prepareSheet(png: string, input: ReturnType<typeof loadPreview> | undefined,
  views: typeof renderViews, signal?: AbortSignal) {
  const preview = input && await preparePreview({
    png, frame: input.frame, camera: input.camera, background: input.background, lines: input.lines, views,
  }, signal)
  return (root: string, id: string, name: string, reference: boolean) => {
    const images: Library['images'] = {}
    const save = (key: string, source: string) => {
      const { width, height } = decodePng(fs.readFileSync(source))
      fileCopy(source, path.join(root, 'images', key + '.png'))
      return images[key] = { width, height }
    }
    const rendered = preview?.(path.join(root, 'preview', id), id)
    const sheet: Sheet = { id, name, reference, views: [id], ...save(id, rendered?.sourceFile ?? png) }
    if (input && rendered) {
      const { transform, metrics, game } = rendered
      if (!Array.isArray(metrics) || metrics.length !== 4) throw Error('实机取景记录不完整')
      for (const [index, source] of game.entries()) {
        const key = id + '-' + (index + 1)
        const size = save(key, source)
        images[key].projection = projection(metrics[index], input.frame.canvas, transform, size)
        sheet.views.push(key)
      }
      rememberScene(root, id, input)
    }
    return { sheet, images }
  }
}

// A cast directory supplies one original per actor. Its runtime layout and
// camera settings stay separate from the board's single-actor preview.
function castInputs(dir:string, doc:Record<string,unknown>) {
  if(!Array.isArray(doc.actors)||!doc.actors.length) throw Error('角色清单缺少人物')
  const preset=readJson(path.join(import.meta.dirname,'../specs/cast-preview.json'))
  if(!isPlainObject(preset))throw Error('角色预览配置无效')
  const {margin,...scene}=preset
  const ids=new Set<string>()
  const inputs=doc.actors.map((actor,i)=>{
    if(!isPlainObject(actor)||typeof actor.id!=='string'||!/^[a-zA-Z0-9_-]+$/.test(actor.id)||
       ids.has(actor.id.toLowerCase()))throw Error('角色标识符无效或重复')
    ids.add(actor.id.toLowerCase())
    const name=text(actor.name,'角色名')
    const input=previewInput({...scene,image:actor.id+'.png',frame:{canvas:doc.canvas,margin}},
      dir,path.resolve(import.meta.dirname,'../../..'))
    return {id:'v'+(i+1),name,reference:false,input}
  })
  return {name:path.basename(dir),inputs}
}

function libraryInputs(source:string) {
  const file=fs.statSync(source).isDirectory()
    ? path.join(source,fs.existsSync(path.join(source,'board.json'))?'board.json':'manifest.json')
    : source
  const doc = readJson(file)
  const dir = path.dirname(file)
  if(isPlainObject(doc)&&'actors' in doc&&!('versions' in doc))return castInputs(dir,doc)
  if (!isPlainObject(doc) || !Array.isArray(doc.versions) || !doc.versions.length || !Array.isArray(doc.references))
    throw Error('需要至少一幅试稿和参考图列表')
  const name=text(doc.name,'工作台名称')
  const items = [...doc.versions.map((item, i) => ({ item, id: 'v' + (i + 1), reference: false })),
    ...doc.references.map((item, i) => ({ item, id: 'r' + (i + 1), reference: true }))]
  const inputs = items.map(({ item, id, reference }) => {
    if (!isPlainObject(item)) throw Error('稿件格式错误')
    const name = text(item.name, '稿件名称')
    const input = reference
      ? relative(dir, item.png, '参考图', { allowedExtensions: ['.png'] }).absolute
      : loadPreview(relative(dir, item.preview, '预览委托', { allowedExtensions: ['.json'] }).absolute)
    return { id, name, reference, input }
  })
  return {name,inputs}
}

// Build a private snapshot. Later edits to an input file cannot move an old discussion.
export async function createLibrary(file: string, root: string, views = renderViews, signal?:AbortSignal) {
  signal?.throwIfAborted()
  if(fs.lstatSync(root,{throwIfNoEntry:false}))throw Error('目标已存在，请指定新工作台目录')
  const {name,inputs}=libraryInputs(path.resolve(file))
  const lib: Library = { id: randomUUID(), name, sheets: [], images: {} }
  const parent=path.dirname(path.resolve(root))
  fs.mkdirSync(parent,{recursive:true})
  const stage=fs.mkdtempSync(path.join(parent,'.art-init-'))
  try {
    for (const { id, name, reference, input } of inputs) {
      const save = await prepareSheet(typeof input === 'string' ? input : input.image,
        typeof input === 'string' ? undefined : input, views, signal)
      signal?.throwIfAborted()
      const { sheet, images } = save(stage, id, name, reference)
      lib.sheets.push(sheet)
      Object.assign(lib.images,images)
    }
    fs.mkdirSync(path.join(stage, 'notes'))
    createJsonOnce(path.join(stage, 'library.json'), lib)
    if(fs.lstatSync(root,{throwIfNoEntry:false}))throw Error('目标已由其他进程创建，请检查目录')
    fs.renameSync(stage,root)
    return lib
  } catch(error) {
    if(path.dirname(stage)===parent&&path.basename(stage).startsWith('.art-init-'))
      fs.rmSync(stage,{recursive:true,force:true,maxRetries:3})
    throw error
  }
}

function readLibrary(dir: string): Library {
  const doc = readJson(path.join(dir, 'library.json'))
  if (!isPlainObject(doc) || !Array.isArray(doc.sheets) || !doc.sheets.length ||
      !isPlainObject(doc.images) || typeof doc.id !== 'string' || typeof doc.name !== 'string')
    throw Error('工作台未初始化')
  for (const [id, image] of Object.entries(doc.images)) {
    if (!/^(v[1-9]\d*(-[1-4])?|r[1-9]\d*)$/.test(id) || !isPlainObject(image) ||
        !Number.isSafeInteger(image.width) || !Number.isSafeInteger(image.height))
      throw Error('图像清单无效')
  }
  for (const sheet of doc.sheets) {
    if (!isPlainObject(sheet) || !Array.isArray(sheet.views) || typeof sheet.id !== 'string' || 'origin' in sheet ||
      typeof sheet.name!=='string'||
      typeof sheet.reference !== 'boolean' || !(sheet.reference ? /^r[1-9]\d*$/ : /^v[1-9]\d*$/).test(sheet.id) ||
      sheet.views[0] !== sheet.id || !sheet.views.every((id: unknown) => typeof id === 'string' && Object.hasOwn(doc.images!, id)))
      throw Error('稿件清单无效')
    if('customName' in sheet&&(sheet.reference||sheet.customName===sheet.name||versionName(sheet.customName)!==sheet.customName))
      throw Error('版本名称无效')
  }
  return {id:doc.id,name:doc.name,sheets:doc.sheets,images:doc.images} as Library
}

export function renameSheet(root:string,lib:Library,id:unknown,previous:unknown,value:unknown) {
  const sheet=sourceSheet(lib,id)
  if(previous!==sheetName(sheet))throw Error('名称已变化，请重新打开重命名窗口')
  const next=renamedSheet(sheet,value)
  // Edit the owning manifest, never the merged view (which omits recycled sheets).
  const file=relative(root,sheet.origin?'editions/'+sheet.id+'/library.json':'library.json','版本清单').absolute
  const doc=readLibrary(path.dirname(file))
  const row=doc.sheets.find(s=>s.id===sheet.id)
  if(doc.id!==lib.id||!row||row.reference||row.name!==sheet.name||row.customName!==sheet.customName)
    throw Error('版本清单已变化，请重新启动工作台')
  if(sheetName(next)===previous)return false
  if(next.customName===undefined)delete row.customName
  else row.customName=next.customName
  writeJsonAtomic(file,doc)
  lib.sheets=lib.sheets.map(s=>s===sheet?next:s)
  return true
}

export function nextVersion(lib: Library) {
  return 'v' + (1 + Math.max(lib.trash?.lastVersion??0,...lib.sheets.filter(s => !s.reference).map(s => Number(s.id.slice(1)))))
}

export function addEdition(lib: Library, edition: Library, origin: Origin) {
  includeEdition(lib,edition,origin,nextVersion(lib))
}

function includeEdition(lib:Library,edition:Library,origin:Origin,expected:string){
  const [sheet] = edition.sheets
  if (edition.id !== lib.id || edition.sheets.length !== 1 || sheet.reference || sheet.id !== expected ||
      Object.keys(edition.images).length !== sheet.views.length ||
      sheet.views.some((key,i) => key !== (i ? sheet.id + '-' + i : sheet.id))) throw Error('版本与来源不符')
  if(origin.kind==='direct'){
    const frame=directFrame(sourceSheet(lib,origin.source),origin.index)
    if(frame.width!==sheet.width||frame.height!==sheet.height||
        frame.width!==edition.images[sheet.id].width||frame.height!==edition.images[sheet.id].height)
      throw Error('另存版本与直出尺寸不符')
  }
  lib.sheets.push({ ...sheet, origin })
  Object.assign(lib.images,edition.images)
}

export function openLibrary(root: string, proposed?:Trash): Library {
  const lib = readLibrary(root)
  const trash=proposed??loadTrash(root,lib.id)
  const retired=new Set(trash?.versions)
  for(const t of trash?.items??[])if(t.kind==='sheet'&&t.erasing)retired.add(t.id)
  let next=Number(nextVersion(lib).slice(1))
  const dir = path.join(root,'editions')
  if (fs.existsSync(dir)) {
    for (const id of fs.readdirSync(dir).filter(x => /^v[1-9]\d*$/.test(x)).sort((a,b)=>+a.slice(1)-+b.slice(1))) {
      if(retired.has(id))continue
      while(retired.has('v'+next))next++
      const folder = path.join(dir,id)
      const edition = readLibrary(folder)
      if (edition.sheets[0].id !== id) throw Error('版本编号不符')
      includeEdition(lib,edition,readOrigin(lib,readJson(path.join(folder,'origin.json'))),'v'+next++)
    }
  }
  if(trash){
    lib.trash=trash
    const removed=new Set(trash.items.filter(v=>v.kind==='sheet').map(v=>v.id))
    lib.sheets=lib.sheets.filter(s=>{
      if(!removed.has(s.id)&&!retired.has(s.id))return true
      for(const image of s.views)delete lib.images[image]
      return false
    })
    if(!lib.sheets.some(s=>!s.reference))throw Error('工作台必须至少保留一幅试稿')
    if(lib.sheets[0].reference)lib.sheets.sort((a,b)=>Number(a.reference)-Number(b.reference))
  }
  return lib
}

export function picture(root: string, lib: Library, id: string) {
  if (!Object.hasOwn(lib.images, id)) throw Error('未找到指定画面')
  return relative(editionRoot(root,lib,id), 'images/' + id + '.png', '图像').absolute
}

export function directPicture(root:string,lib:Library,id:string,n:number) {
  directFrame(sourceSheet(lib,id),n)
  return relative(root,'editions/'+id+'/direct/'+n+'.png','直出').absolute
}
