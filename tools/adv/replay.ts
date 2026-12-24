// Rebuild one complete foreground timeline. Never open a game database.
import { mkdir, readFile, writeFile, copyFile } from 'node:fs/promises'
import { constants } from 'node:fs'
import { execFileSync } from 'node:child_process'
import { join, resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs, isDeepStrictEqual } from 'node:util'
import { readStory, storyTitle } from '../../src/cli/repl/web/frontend/adv/story.ts'
import { bindBackgrounds, requirePng, type BackgroundChange } from '../../scripts/adv-backgrounds.ts'
import { prepareTurn, selectionCatalog, type Bundle, type Turn } from './selection.ts'

const here = dirname(fileURLToPath(import.meta.url))
type Replay = { title: string; bundle: string; scene: string; turns: Turn[]; viewpoint?: string }
const read = async (file: string) => JSON.parse(await readFile(file, 'utf8'))
const save = (file: string, value: unknown) => writeFile(file, JSON.stringify(value, null, 2) + '\n', {flag:'wx'})
const {values: args} = parseArgs({options:{
  input:{type:'string'}, output:{type:'string'}, live:{type:'boolean'}, results:{type:'string'}
}})
if (!args.input || !args.output || !!args.live === !!args.results) {
  throw new Error('node tools/adv/replay.ts --input FILE --output NEW_DIR (--results CACHE_DIR | --live)')
}

const config: Replay = await read(args.input)
const title = storyTitle(config.title)
const bundlePath = resolve(dirname(args.input), config.bundle)
const bundle: Bundle & { scenes: Record<string, string> } = await read(bundlePath)
if (!Object.hasOwn(bundle.scenes, config.scene)) throw new Error('场景未绑定背景包')
let current = bundle.scenes[config.scene]
const catalog = selectionCatalog(bundle)
if (!Object.hasOwn(catalog,current)) throw new Error('没有开场背景')
const output = resolve(args.output)
const records = join(output,'records')
await mkdir(dirname(output), { recursive: true })
await mkdir(output)
await mkdir(records)
const required = new Map<string, typeof catalog[string] & {id: string; firstPage: string}>()
const pages = []
let last = -1
for (const turn of config.turns) {
  if (turn.turn <= last) throw new Error('无效回合')
  last = turn.turn
  const {request, frames} = prepareTurn(turn,catalog,current,config.viewpoint)
  const key = String(turn.turn)
  const input = join(records,key+'.input.json')
  const reply = join(records,key+'.output.json')
  await save(input,request)
  if (args.live) {
    execFileSync(process.platform==='win32'?'python':'python3',[join(here,'select.py'),input,reply],
      {stdio:'inherit',windowsHide:true})
  } else {
    const original = await read(join(args.results!,key+'.input.json'))
    if (!isDeepStrictEqual(request,original)) throw new Error('第 '+key+' 轮输入或起始画面与记录不一致')
    await copyFile(join(args.results!,key+'.output.json'),reply,constants.COPYFILE_EXCL)
  }
  const { value }: {value:{changes: BackgroundChange[]}} = await read(reply)
  const bound = bindBackgrounds(Object.keys(catalog),current,frames,value.changes)
  current = bound.end
  for (const {data,background,changed} of bound.frames) {
    if (!required.has(background)) {
      required.set(background, {id:background, ...catalog[background], firstPage:data.id})
    }
    pages.push({...data,background:'./assets/'+background+'.png',motion:changed?'fade':'cut'})
  }
}
if (!pages.length) throw new Error('空回放')
await mkdir(join(output,'assets'))
const missing = []
for (const id of required.keys()) {
  try {
    const bytes = await readFile(join(dirname(bundlePath),id+'.png'))
    requirePng(bytes)
    await writeFile(join(output,'assets',id+'.png'),bytes,{flag:'wx'})
  } catch (e) {
    if (!(e instanceof Error) || !('code' in e) || e.code!=='ENOENT') throw e
    missing.push(id)
  }
}
await save(join(output,'missing.json'),missing)
await save(join(output,'requests.json'),missing.map(id=>required.get(id)))
if (missing.length) throw new Error('缺少背景，见 missing.json。补图后可用 records 离线再建。')
const story = {title,pages}
readStory(story, 'http://127.0.0.1/')
await save(join(output,'story.json'),story)
console.log(pages.length+' 页，'+required.size+' 张背景，已生成 '+join(output,'story.json'))
