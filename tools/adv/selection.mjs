import { catalogId } from '../../scripts/adv-backgrounds.mjs'
import { replayPages } from '../../src/cli/repl/web/frontend/adv/pages.ts'

function nonempty(value) {
  return typeof value === 'string' && value.trim().length > 0
}

// Only spatial boundaries belong in model input. Do not include the art brief or captions.
export function selectionCatalog(bundle) {
  const catalog = {}
  const hasSpaces = Object.hasOwn(bundle, 'spaces')
  if (hasSpaces && (!bundle.spaces || typeof bundle.spaces !== 'object' || Array.isArray(bundle.spaces))) {
    throw new Error('无效空间目录')
  }
  const places = new Set()
  for (const entry of bundle.backgrounds) {
    if (!catalogId(entry.id) || Object.hasOwn(catalog, entry.id)) {
      throw new Error('无效背景编号')
    }
    if (!nonempty(entry.title) || !nonempty(entry.condition)) throw new Error('缺少地点或时间')
    const item = { place: entry.title, time: entry.condition }
    if (hasSpaces) {
      if (!nonempty(entry.place) || !Object.hasOwn(bundle.spaces, entry.place) ||
          !nonempty(bundle.spaces[entry.place])) throw new Error('缺少背景空间说明 ' + entry.id)
      item.space = bundle.spaces[entry.place]
      places.add(entry.place)
    }
    if (Object.hasOwn(entry, 'weather')) item.weather = entry.weather
    catalog[entry.id] = item
  }
  if (hasSpaces && Object.keys(bundle.spaces).length !== places.size) throw new Error('空间目录有多余条目')
  return catalog
}

export function prepareTurn(turn, catalog, start, viewpoint) {
  if (!Number.isSafeInteger(turn.turn) || turn.turn < 0 || typeof turn.input !== 'string' ||
      Object.hasOwn(turn,'body') === Object.hasOwn(turn,'pages')) throw new Error('无效回合')
  const request = { catalog, start, player: turn.input }
  if (viewpoint !== undefined || Object.hasOwn(turn, 'body')) {
    if (!nonempty(viewpoint)) throw new Error('无效主控名')
    request.viewpoint = viewpoint
  }
  let frames
  if (Object.hasOwn(turn,'body')) {
    if (!nonempty(turn.body)) throw new Error('无效正文')
    // Copy only the transcript. An imported record cannot attach an asset URL.
    frames = replayPages({ turns: [{turn:turn.turn,input:turn.input,body:turn.body}] })
    request.pages = frames.map(({speaker, text}, i) => ({page:i+1, speaker, body:text}))
  } else {
    if (!Array.isArray(turn.pages) || !turn.pages.length || !turn.pages.every(nonempty)) {
      throw new Error('无效分页')
    }
    request.pages = turn.pages.map((body,i)=>({page:i+1,body}))
    frames = turn.pages.map((text,i)=>({
      id:turn.turn+'-'+(i+1),turn:turn.turn,player:turn.input,speaker:null,text,silent:false,actors:[]
    }))
  }
  return {request, frames}
}
