import { catalogId } from '../../src/cli/repl/web/frontend/adv/background.ts'
import type { Page } from '../../src/cli/repl/web/frontend/adv/story.ts'
import { replayPages } from '../../src/cli/repl/web/frontend/adv/pages.ts'

type Background = { id: string; title: string; condition: string; place?: string; weather?: string }
export type Bundle = { backgrounds: Background[]; spaces?: Record<string, string> }
export type Turn = { turn: number; input: string; body?: string; pages?: string[] }
type Place = { place: string; time: string; space?: string; weather?: string }
type Catalog = Record<string, Place>
type Frame = Pick<Page, 'id' | 'turn' | 'player' | 'speaker' | 'text' | 'silent' | 'actors'> & Partial<Pick<Page, 'background'>>
type Request = {
  catalog: Catalog
  start: string
  player: string
  viewpoint?: string
  pages: { page: number; body: string; speaker?: string | null }[]
}
function nonempty(value: unknown): value is string {
  return typeof value === 'string' && value.trim().length > 0
}

// Only spatial boundaries belong in model input. Do not include the art brief or captions.
export function selectionCatalog(bundle: Bundle) {
  const catalog: Catalog = {}
  const hasSpaces = Object.hasOwn(bundle, 'spaces')
  const spaces = hasSpaces ? bundle.spaces : undefined
  if (hasSpaces && (!spaces || typeof spaces !== 'object' || Array.isArray(spaces))) {
    throw new Error('无效空间目录')
  }
  const places = new Set<string>()
  for (const entry of bundle.backgrounds) {
    if (!catalogId(entry.id) || Object.hasOwn(catalog, entry.id)) {
      throw new Error('无效背景编号')
    }
    if (!nonempty(entry.title) || !nonempty(entry.condition)) throw new Error('缺少地点或时间')
    const item: Place = { place: entry.title, time: entry.condition }
    if (spaces) {
      if (!nonempty(entry.place) || !Object.hasOwn(spaces, entry.place) ||
          !nonempty(spaces[entry.place])) throw new Error('缺少背景空间说明 ' + entry.id)
      item.space = spaces[entry.place]
      places.add(entry.place)
    }
    if (Object.hasOwn(entry, 'weather')) item.weather = entry.weather
    catalog[entry.id] = item
  }
  if (spaces && Object.keys(spaces).length !== places.size) throw new Error('空间目录有多余条目')
  return catalog
}

export function prepareTurn(turn: Turn, catalog: Catalog, start: string, viewpoint?: string) {
  if (!Number.isSafeInteger(turn.turn) || turn.turn < 0 || typeof turn.input !== 'string' ||
      Object.hasOwn(turn,'body') === Object.hasOwn(turn,'pages')) throw new Error('无效回合')
  const request: Omit<Request, 'pages'> = { catalog, start, player: turn.input }
  if (viewpoint !== undefined || Object.hasOwn(turn, 'body')) {
    if (!nonempty(viewpoint)) throw new Error('无效主控名')
    request.viewpoint = viewpoint
  }
  let frames: Frame[]
  let pages: Request['pages']
  if (Object.hasOwn(turn,'body')) {
    if (!nonempty(turn.body)) throw new Error('无效正文')
    // Copy only the transcript. An imported record cannot attach an asset URL.
    frames = replayPages({ turns: [{turn:turn.turn,input:turn.input,body:turn.body}] })
    pages = frames.map(({speaker, text}, i) => ({page:i+1, speaker, body:text}))
  } else {
    if (!Array.isArray(turn.pages) || !turn.pages.length || !turn.pages.every(nonempty)) {
      throw new Error('无效分页')
    }
    pages = turn.pages.map((body,i)=>({page:i+1,body}))
    frames = turn.pages.map((text,i)=>({
      id:turn.turn+'-'+(i+1),turn:turn.turn,player:turn.input,speaker:null,text,silent:false,actors:[]
    }))
  }
  return {request: {...request, pages}, frames}
}
