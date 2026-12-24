import {
  isPlainObject, requireNonEmptyString as text, requireNonNegInt, requirePositiveInt, validateRect,
} from '../contracts/manifest-boundary.ts'
import type { Library } from './library.ts'
import type { Layer, Origin, PaintMode, Scope, Sheet } from './protocol.ts'
import { studies, purposes, type Direction, type Capture, type Study, type Reference } from './protocol.ts'

export function sourceSheet(lib: Library, raw: unknown) {
  const sheet = lib.sheets.find(s => s.id === raw && !s.reference)
  if (!sheet) throw Error('请选择底稿，参考图和实机截图不能作为底稿')
  return sheet
}

function scopeOf(raw: unknown, sheet: Sheet): Scope {
  if (isPlainObject(raw)) {
    if (Object.keys(raw).some(k=>!['kind','protected','keepContour','regions'].includes(k)) ||
        ('keepContour' in raw && raw.keepContour!==true)) throw Error('修改范围或轮廓保护无效')
    const protection: Pick<Scope,'protected'|'keepContour'>={}
    if ('protected' in raw) {
      if (!Array.isArray(raw.protected) || !raw.protected.length) throw Error('请明确保留区域')
      protection.protected=raw.protected.map(v=>validateRect(v,sheet,'保留区域'))
    }
    if (raw.keepContour) protection.keepContour=true
    if (raw.kind === 'whole' && !('regions' in raw)) return {kind:'whole',...protection}
    if (raw.kind === 'local' && Array.isArray(raw.regions) && raw.regions.length) {
      const regions = raw.regions.map(v => validateRect(v,sheet,'试作区域'))
      return {kind:'local',regions,...protection}
    }
  }
  throw Error('请明确选择整幅或框选原画区域')
}

function bounded(value:unknown,label:string,max:number) {
  const str=text(value,label)
  if(str.length>max)throw Error(label+'过长')
  return str
}

function directionOf(lib:Library,source:string,raw:unknown):Direction {
  if(!isPlainObject(raw)||typeof raw.study!=='string'||!Object.hasOwn(studies,raw.study)||
     !Array.isArray(raw.references)) throw Error('创作说明无效')
  const ids=new Set(lib.sheets.map(s=>s.id))
  ids.delete(source)
  const references=raw.references.map((v):Reference=>{
    if(!isPlainObject(v)||typeof v.id!=='string'||!ids.delete(v.id)||
       typeof v.purpose!=='string'||!Object.hasOwn(purposes,v.purpose)) throw Error('参考图或用途无效')
    return {id:v.id,purpose:v.purpose as Reference['purpose'],...('note' in v?{note:bounded(v.note,'参考说明',500)}:{})}
  })
  if(raw.study==='combination'&&!references.some(v=>v.purpose==='pose'||v.purpose==='expression'))
    throw Error('组合需要指定一张动作或表情参考图')
  return {study:raw.study as Study,references,
    ...('scene' in raw?{scene:bounded(raw.scene,'表演情境',2000)}:{}),
    ...('style' in raw?{style:bounded(raw.style,'美术标准',8000)}:{})}
}

export function captureOf(value:unknown):Capture {
  if(!isPlainObject(value)||!Array.isArray(value.frames))throw Error('直出记录无效')
  const positions=new Set<number>()
  const frames=value.frames.map(f=>{
    if(!isPlainObject(f)||!Array.isArray(f.imports))throw Error('直出画面记录无效')
    const imports=f.imports.map(n=>{
      const pos=requirePositiveInt(n,'导入次序')
      if(positions.has(pos))throw Error('导入次序重复')
      positions.add(pos)
      return pos
    })
    return {width:requirePositiveInt(f.width,'宽度'),height:requirePositiveInt(f.height,'高度'),imports}
  })
  return {calls:requireNonNegInt(value.calls,'生图次数'),frames}
}

export function readLayers(raw: unknown): Layer[] {
  if (!Array.isArray(raw) || !raw.length) throw Error('试画没有独立的效果层')
  return raw.map(layer => {
    if (!isPlainObject(layer) || typeof layer.opacity !== 'number' || !Number.isFinite(layer.opacity) ||
        layer.opacity <= 0 || layer.opacity > 100) throw Error('效果层不透明度无效')
    return {name:text(layer.name,'图层名'), mode:text(layer.mode,'混合模式'), opacity:layer.opacity}
  })
}

export function mixOf(lib: Library, source: unknown, raw: unknown) {
  const sheet = sourceSheet(lib,source)
  const trial = sheet.origin
  if (trial?.kind !== 'trial' || !Array.isArray(raw) || raw.length !== trial.layers.length ||
    raw.some(v => !Number.isInteger(v) || v < 0 || v > 100)) throw Error('图层组合与试画不匹配')
  return {sheet, trial, levels:raw as number[]}
}

export function directFrame(sheet:Sheet,index:number) {
  const frame=sheet.origin?.kind==='generate'&&Number.isSafeInteger(index)&&index>0&&sheet.origin.capture?.frames[index-1]
  if(!frame)throw Error('该版本没有这张直出')
  return frame
}

export function readOrigin(lib: Library, raw: unknown): Origin {
  if (!isPlainObject(raw)) throw Error('版本来源缺失')
  const base = sourceSheet(lib,raw.source)
  const source = base.id
  if(raw.kind==='direct'){
    const index=requirePositiveInt(raw.index,'直出序号')
    directFrame(base,index)
    return {kind:'direct',source,index}
  }
  const common = {source,goal:text(raw.goal,'目标'),summary:text(raw.summary,'说明'),
    scope:scopeOf(raw.scope,base), changed:requireNonNegInt(raw.changed,'改动像素')}
  const extra:Pick<Origin,'direction'|'capture'|'delta'>={}
  if('direction' in raw)extra.direction=directionOf(lib,source,raw.direction)
  if('delta' in raw){
    if(!isPlainObject(raw.delta))throw Error('改动记录无效')
    extra.delta={bounds:validateRect(raw.delta.bounds,base,'改动范围'),contour:requireNonNegInt(raw.delta.contour,'轮廓变化')}
  }
  if(raw.kind==='generate'&&'capture' in raw)extra.capture=captureOf(raw.capture)
  if (raw.kind === 'trial') return {...common,...extra,kind:raw.kind, layers:readLayers(raw.layers)}
  if (raw.kind === 'generate') return {...common,...extra,kind:raw.kind}
  if (raw.kind === 'mix') return {...common, kind:raw.kind, levels:mixOf(lib,source,raw.levels).levels}
  throw Error('未知来源')
}

export type PaintRequest = {source:string; mode:PaintMode; goal:string; scope:Scope; refs:string[]; direction?:Direction}
export function paintRequest(lib: Library, raw: unknown): PaintRequest {
  if (!isPlainObject(raw) || (raw.mode !== 'trial' && raw.mode !== 'generate')) throw Error('请选择试画或生成')
  const sheet = sourceSheet(lib,raw.source)
  const goal = text(raw.goal,'目标')
  if (goal.length > 4000) throw Error('目标不能超过 4000 字')
  const direction='direction' in raw ? directionOf(lib,sheet.id,raw.direction) : undefined
  const refs=raw.refs
  if (!Array.isArray(refs) || new Set(refs).size !== refs.length ||
      (direction ? direction.references.length!==refs.length||direction.references.some((v,i)=>refs[i]!==v.id)
        : refs.some(key=>!lib.sheets.some(s=>s.reference&&s.id===key)))) throw Error('参考图未知或重复，或排序与用途不符')
  return {source:sheet.id,mode:raw.mode,goal,scope:scopeOf(raw.scope,sheet),refs,...(direction?{direction}:{})}
}
