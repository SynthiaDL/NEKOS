import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import { promptOf, readAgentSpec } from '../config.ts'
import { paintInStudio } from '../agent/studio.ts'
import type { RoleRunner } from '../agent/runner.ts'
import { studioBinaries } from '../agent/runner.ts'
import { runProcess } from '../shared/process.ts'
import { readJson, createJsonOnce, sameFile } from '../shared/files.ts'
import { isPlainObject, requirePositiveInt, resolveSafeRelativePath as relative } from '../contracts/manifest-boundary.ts'
import { outputCompiler } from '../contracts/output.ts'
import { fileCopy } from '../design/preview.ts'
import { artworkBounds } from '../image/alpha.ts'
import { decodePng, restoreClearedRgb } from '../image/png.ts'
import { checkPixels, frameDelta, pixelsEqual, regionMask } from '../image/pixels.ts'
import { checkXcfHeader } from '../image/xcf.ts'
import { picture, editionRoot, type Library } from './library.ts'
import { readLayers, type PaintRequest } from './version-data.ts'
import { studies, purposes, type Layer, type PaintMode, type Scope } from './protocol.ts'

const here = import.meta.dirname
export function artist(mode: PaintMode) {
  const role = mode === 'trial' ? 'board_trial' : 'board_generate'
  const raw = readJson(path.join(here,mode+'.json'))
  const { spec, output } = readAgentSpec(role,raw,path.dirname(here),['PLAN'],outputCompiler())
  return { role, spec, output } as const
}

function settings() {
  const v = readJson(path.join(here,'workshop.json'))
  if (!isPlainObject(v) || (v.rgbTolerance !== 0 && v.rgbTolerance !== 1)) throw Error('缺少工作室配置或母版容差无效')
  return { startup:requirePositiveInt(v.startupTimeoutSec,'工作室启动超时'),
    render:requirePositiveInt(v.renderTimeoutSec,'图层合成超时'), rgbTolerance:v.rgbTolerance }
}

export function master(root: string, lib: Library, id: string) {
  const entry = lib.sheets.find(s=>s.id===id)
  if (!entry?.origin || entry.origin.kind === 'mix'||entry.origin.kind==='direct') throw Error('此稿没有独立母版')
  return relative(editionRoot(root,lib,id),'master.xcf','母版').absolute
}

export function limitsFor(source: string, scope: Scope) {
  const base = decodePng(fs.readFileSync(source))
  artworkBounds(base)
  const mask = scope.kind === 'local' ? regionMask(base.width,base.height,scope.regions) :
    scope.protected ? new Uint8Array(base.width*base.height).fill(255) : null
  if(mask&&scope.protected){
    for(const r of scope.protected)for(let y=r.top;y<r.top+r.height;y++)
      mask.fill(0,y*base.width+r.left,y*base.width+r.left+r.width)
    if(!mask.includes(255))throw Error('保留区覆盖了全部可修改范围')
  }
  return (file: string) => {
    if (!fs.lstatSync(file).isFile()) throw Error('输出必须是普通文件')
    const frame = decodePng(fs.readFileSync(file))
    artworkBounds(frame)
    if(scope.keepContour){
      if(frame.width!==base.width||frame.height!==base.height)throw Error('保护轮廓时画布尺寸必须不变')
      for(let i=3;i<frame.rgba.length;i+=4)
        if((frame.rgba[i]>=128)!==(base.rgba[i]>=128))throw Error('透明轮廓发生变化')
    }
    if (mask) return checkPixels('试作',base,frame,mask)
    return frame.width === base.width && frame.height === base.height
      ? frameDelta(base,frame).changed : frame.width * frame.height
  }
}

export function commission(lib: Library, plan: PaintRequest) {
  const cfg = artist(plan.mode)
  const {direction,...core}=plan
  const refs=plan.refs.map((id,i)=>{
    const use=direction?.references[i]
    return {id,attachment:i+2,name:lib.sheets.find(s=>s.id===id)!.name,
      ...(use?{purpose:purposes[use.purpose],note:use.note}:{})}
  })
  const info = { ...core,refs,width:lib.images[plan.source].width,height:lib.images[plan.source].height,
    ...(direction?{study:studies[direction.study],scene:direction.scene,style:direction.style}:{}) }
  const variables={PLAN:JSON.stringify(info)}
  return {cfg,variables,prompt:promptOf(cfg.spec,variables)}
}

export async function runArtist(root: string, lib: Library, plan: PaintRequest, dir: string,
  signal: AbortSignal, runner: 'codex' | RoleRunner, prepared=commission(lib,plan)) {
  const {cfg,variables,prompt}=prepared
  const base = picture(root,lib,plan.source)
  limitsFor(base,plan.scope)
  const images = [base,...plan.refs.map(k=>picture(root,lib,k))]
  const result = await paintInStudio({ ...cfg, folder:dir, startup:settings().startup,
    variables, images, runner, signal, expectedPrompt:prompt,
    charge:()=>createJsonOnce(path.join(dir,'dispatch.json'),{ plan, model:cfg.spec.model,
      imageGeneration:cfg.spec.imageGeneration, time:Date.now() }) })
  if (images.some((f,i)=>!sameFile(f,path.join(dir,'inputs','sample-'+(i+1)+'.png')))) throw Error('工作室输入已变化')
  const output = decodePng(fs.readFileSync(result.file))
  if (images.some(f=>pixelsEqual(output,decodePng(fs.readFileSync(f))))) throw Error('交稿与底稿或参考图相同')
  return result
}

export type LayerRenderer = (xcf: string, dir: string, levels: number[] | null, signal: AbortSignal) => Promise<Layer[]>
export const renderLayers: LayerRenderer = async (xcf,dir,levels,signal) => {
  const tools = studioBinaries()
  const copy = fileCopy(xcf,path.join(dir,'render.xcf'))
  const {code}=await runProcess({command:tools.python, cwd:dir, signal, timeoutSec:settings().render,
    args:['-I',path.join(here,'../adapters/board_layers.py'),tools.console,copy],
    stdinText:JSON.stringify(levels), eventsFile:path.join(dir,'render.log'), stderrFile:path.join(dir,'render.stderr.log')})
  if (code !== 0 || !sameFile(copy,xcf)) throw Error('GIMP 无法核验独立效果层，请检查母版与本地配置')
  return readLayers(readJson(path.join(dir,'layers.json')))
}

export type Artwork = {file:string; xcf:string; summary:string}
// A GIMP projection can clear RGB under zero alpha even with save-transparent.
// Never alter the submitted evidence or the bytes used by strict validation.
export function gimpExports(source:string, dir:string) {
  const base=decodePng(fs.readFileSync(source))
  return (file:string,kind:'candidate'|'base'|'result'|`layer-${number}`)=>{
    if(!fs.lstatSync(file).isFile())throw Error('输出必须是普通文件')
    const original=fs.readFileSync(file)
    const restored=restoreClearedRgb(base,original)
    if(restored===original)return file
    const copy=path.join(dir,'restored-'+kind+'.png')
    fs.writeFileSync(copy,restored,{flag:'wx'})
    return copy
  }
}

export async function verifyArt(source: string, art: Artwork, plan: PaintRequest, dir: string,
  signal: AbortSignal, render: LayerRenderer) {
  const masterFile = fileCopy(art.xcf,path.join(dir,'master.xcf'))
  checkXcfHeader(masterFile,'母版')
  const inspect = limitsFor(source,plan.scope)
  const prepare=gimpExports(source,dir)
  const candidate=prepare(art.file,'candidate')
  const changed = inspect(candidate)
  if (!changed) throw Error('没有可见改动')
  if (plan.mode === 'generate') return { png:candidate, masterFile, changed, layers:undefined }
  const checks=path.join(dir,'checks')
  fs.mkdirSync(checks)
  let layers:Layer[]
  try {
    layers=await render(masterFile,dir,null,signal)
    signal.throwIfAborted()
    const files=fs.readdirSync(checks)
    const required=new Set(layers.map((_,i)=>i+'.png'))
    const restore=gimpExports(source,checks)
    for(const [i,file] of files.entries()){
      if(!/^\d+(?:-\d+)*\.png$/.test(file))throw Error('图层核验记录无效')
      required.delete(file)
      inspect(restore(path.join(checks,file),`layer-${i}`))
    }
    if(!layers.length||required.size)throw Error('缺少独立效果层核验图')
  } finally {
    fs.rmSync(checks,{recursive:true,force:true,maxRetries:3})
  }
  const png = prepare(path.join(dir,'result.png'),'result')
  const base = prepare(path.join(dir,'base.png'),'base')
  if (frameDelta(decodePng(fs.readFileSync(source)),decodePng(fs.readFileSync(base))).changed)
    throw Error('关闭所有效果未还原底稿')
  // The XCF projection is authoritative, including rounding in its stored opacity.
  const projected = inspect(png)
  const a = decodePng(fs.readFileSync(png)), b = decodePng(fs.readFileSync(candidate))
  const tolerance = settings().rgbTolerance
  if (!projected || a.width !== b.width || a.height !== b.height ||
      a.rgba.some((v,i)=>Math.abs(v-b.rgba[i])>(i%4===3?0:tolerance))) throw Error('母版与提交稿不一致')
  return { png, masterFile, changed:projected, layers }
}

export function assertLayers(expected: Layer[], actual: Layer[]) {
  if (!equal(expected,actual)) throw Error('母版图层已变化，请重新打开试稿')
}
