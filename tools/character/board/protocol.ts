// Coordinates always belong to the named raster, never the browser viewport.
export type Rect = { left: number; top: number; width: number; height: number }
export type Mark = Rect & { image: string }
export type PaintMode = 'trial' | 'generate'
export type Scope = ({ kind: 'whole' } | { kind: 'local'; regions: Rect[] }) & {
  protected?: Rect[]; keepContour?: true
}
export const studies = { free: '自由创作', pose: '动作', expression: '表情', combination: '动作与表情' } as const
export const purposes = { identity:'角色造型', style:'美术风格', pose:'动作', expression:'表情', other:'其他' } as const
export type Study = keyof typeof studies
export type Reference = { id:string; purpose:keyof typeof purposes; note?:string }
export type Direction = { study:Study; scene?:string; style?:string; references:Reference[] }
export type Capture = { calls:number; frames:{width:number; height:number; imports:number[]}[] }
export const decisions = { undecided:'待定', keep:'保留', reject:'淘汰' } as const
export type Reading = { pose:string; expression:string; impression:string; decision:keyof typeof decisions }
export type RecordEntry = Reading & { id:string; sheet:string; time:number }
export type Records = Record<string,RecordEntry>
export type Layer = { name: string; opacity: number; mode: string }
export type ArtworkOrigin = {
  source: string; goal: string; scope: Scope; summary: string; changed: number
  direction?: Direction; capture?: Capture; delta?: {bounds:Rect; contour:number}
} & ({kind: 'trial'; layers: Layer[]} | {kind: 'generate'} | {kind: 'mix'; levels: number[]})
// A copy of an ImageGen frame is a new starting image, with no edit claims.
export type DirectOrigin = {
  kind:'direct'; source:string; index:number
  goal?:never; direction?:never; delta?:never; capture?:never
}
export type Origin = ArtworkOrigin | DirectOrigin
export const savedDirect=(sheets:Sheet[],source:string,index:number)=>sheets.find(s=>
  s.origin?.kind==='direct'&&s.origin.source===source&&s.origin.index===index)
export type Adoption = { id: string; sheet: string; time: number }
export type WorkTask = { id: string; number: number; source: string; mode: PaintMode | 'mix'; goal: string
  status: 'working' | 'cancelling' | 'cancelled' | 'failed' | 'ready' | 'archived'; message: string; result?: string }
export const removalNames={sheet:'立绘版本', task:'制作任务', note:'讨论记录'} as const
export type RemovalTarget={kind:keyof typeof removalNames; id:string}
export type Removal=RemovalTarget & {
  title:string; notes:{id:string; number:number; answered:boolean}[]
  requires:string[]
}
export type Recycled=Removal & {time:number; erasing?:true}
export type RemovalPlan=Removal & {revision:string; action:'delete'|'restore'|'purge'; reading?:string | null}
export type Work = { revision: string; sheets: Sheet[]; adoptions: Adoption[]; tasks: WorkTask[]; records:Records; recordRevision:number }
  & { past:WorkTask[]; trash:Recycled[] }
export type Sheet = {
  id: string
  name: string
  // Personal labels stay local. Model inputs keep the original name.
  customName?: string
  reference: boolean
  width: number
  height: number
  views: string[]
  origin?: Origin
}
export const sheetName=(s:Sheet)=>s.customName??s.name
export const sheetTitle=(s:Sheet)=>s.id.toUpperCase()+' · '+sheetName(s)
export const downloadName=(s:Sheet,extension:'png'|'xcf')=>(s.customName??s.id)+'.'+extension

export function matchesSheet(s:Sheet,record:Reading|undefined,query:string){
  return [s.id,sheetName(s),record?.pose,record?.expression,record?.impression,record&&decisions[record.decision]]
    .join(' ').normalize().toLowerCase().includes(query.trim().normalize().toLowerCase())
}

export function versionName(value:unknown) {
  if(typeof value!=='string')throw Error('请输入版本名称')
  const name=value.trim().normalize().replace(/(?:\.(?:png|xcf)\s*)+$/i,'').trimEnd()
  if(!name)throw Error('请输入版本名称')
  if([...name].length>80)throw Error('版本名称最多 80 个字')
  if(!name.isWellFormed()||/[<>:"/\\|?*\p{Cc}\u202a-\u202e\u2066-\u2069]/u.test(name)||name.endsWith('.'))
    throw Error('名称不能含有 / \\ : * ? " < > | 或控制字符，也不能以句点结尾')
  if(/^(con|prn|aux|nul|(?:com|lpt)[0-9¹²³]) *(?:\.|$)/i.test(name))throw Error('请避开系统保留的文件名')
  return name
}
export function renamedSheet(sheet:Sheet,value:unknown):Sheet {
  // Imported titles may contain characters that cannot be used for a download.
  const name=value===sheet.name?sheet.name:versionName(value)
  const next={...sheet}
  if(name===sheet.name)delete next.customName
  else next.customName=name
  return next
}
export type Paper = 'gray' | 'white' | 'black' | 'grid'
export type Question = {
  text: string
  mark: Mark
  paper: Paper
  beside: string | null
  parent?: string
  blind?: true
}
export type Job = { state: 'running' | 'cancelling' | 'cancelled' | 'failed'; message: string; attempt: string }
export type Answer = { text: string; marks: Mark[]; source?: 'codex' }
export type Thread = Question & {
  id: string
  number: number
  time: number
  example: boolean
  answer: Answer | null
  job?: Job
}
export type Board = { id: string; name: string; sheets: Sheet[] }
export type BoardInfo = Board & Work & { path:string }
export type PageEntry = { token:string; library:BoardInfo } | { challenge:string }
export const modes = ['原画', '桌面短句', '桌面长句', '手机短句', '手机长句']
export const papers: Record<Paper, string> = { gray: '浅灰', white: '白色', black: '黑色', grid: '透明网格' }

export function detailBounds(pin: Mark, image: Pick<Rect,'width'|'height'>): Rect {
  const pad = Math.max(80, Math.round(Math.max(pin.width, pin.height) / 4))
  const left = Math.max(0, pin.left - pad), top = Math.max(0, pin.top - pad)
  return { left, top,
    width: Math.min(image.width, pin.left + pin.width + pad) - left,
    height: Math.min(image.height, pin.top + pin.height + pad) - top }
}

export function showDetail(sheets:Sheet[],q:Pick<Question,'mark'|'blind'>) {
  const s=sheets.find(v=>v.id===q.mark.image)
  return !(q.blind&&s&&q.mark.width===s.width&&q.mark.height===s.height)
}

export function directViews(sheets:Sheet[],question:Pick<Question,'mark'|'beside'|'blind'>) {
  if(question.blind)return []
  return sheets.filter(s=>s.views.includes(question.mark.image)||s.views.includes(question.beside??''))
    .flatMap(s=>s.origin?.capture?.frames.map((frame,i)=>({
      key:'direct/'+s.id+'/'+(i+1),sheet:s.id,index:i+1,width:frame.width,height:frame.height
    }))??[])
}

// The browser shows this list before dispatch. The server independently
// derives the same scope from the persisted question and its own library.
export function materials(sheets: Sheet[], question: Pick<Question, 'mark' | 'beside' | 'blind'>) {
  const targets = [question.mark.image, ...(question.beside ? [question.beside] : [])]
  const related = sheets.filter(s => targets.some(id => s.views.includes(id)))
  const required = [...new Set([...targets, ...related.map(s => s.id)])]
  if(question.blind)return {required,optional:[] as string[]}
  const optional = sheets.filter(s => s.reference || related.includes(s))
    .flatMap(s => s.views.filter(key => !required.includes(key)))
  for(const s of sheets)if(!s.reference&&!related.includes(s))optional.push(s.id)
  return { required, optional }
}

export function ancestry(notes: Thread[], parent: string | undefined) {
  const byId = new Map(notes.map(n => [n.id, n]))
  const chain: Thread[] = []
  while (parent !== undefined) {
    const prior = byId.get(parent)
    if (!prior?.answer || !byId.delete(parent)) throw Error('追问需要同一工作台内已回复的问题')
    chain.push(prior)
    parent = prior.parent
  }
  return chain.reverse()
}
