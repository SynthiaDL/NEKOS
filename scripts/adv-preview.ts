// Run a local ADV preview. Only the selected story and the images it uses are served.
import { listenLocal, localAddress, type PreviewAsset } from './preview-server.ts'
import { readFile, realpath } from 'node:fs/promises'
import { createServer } from 'node:http'
import { basename, dirname, join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { installPortraits } from '../src/cli/repl/web/frontend/adv/portraits.ts'
import { readPortraitManifest } from './adv-portraits.ts'
import { readStory } from '../src/cli/repl/web/frontend/adv/story.ts'
import { bundle } from './build-web.ts'
import { bindBackgrounds, requirePng, type BackgroundChange } from './adv-backgrounds.ts'
import { catalogId } from '../src/cli/repl/web/frontend/adv/background.ts'

const root = fileURLToPath(new URL('../', import.meta.url))
const web = join(root, 'src/cli/repl/web/frontend/adv')
const content = join(root, 'content/nekopara')
const backgrounds = join(content, 'assets/backgrounds')
const json = async (file: string) => JSON.parse(await readFile(file, 'utf8'))

type Background = {
  id: string; place: string; condition: string; title: string; caption: string; reference: string | null; view?: string | null
}
type Tour = { scenes: Record<string, string>; backgrounds: Background[] }

export function tour(bundle: Tour, scene: string) {
  if (!Object.hasOwn(bundle.scenes, scene)) throw new Error('背景包没有该场景')
  const first = bundle.scenes[scene]
  const entries = new Map<string, Background>()
  for (const entry of bundle.backgrounds) {
    const {id, place, condition, title, caption, reference, view} = entry
    if (!catalogId(id) || entries.has(id) ||
        ![id, place, condition, title, caption].every(s => typeof s === 'string' && s.trim()) ||
        place.startsWith('local-') ||
        (view !== undefined && view !== null &&
         (typeof view !== 'string' || !view.trim() || reference !== null))) {
      throw new Error('背景条目无效或重复')
    }
    entries.set(id, entry)
  }
  if (!entries.has(first)) throw new Error('缺少开场背景')
  for (const entry of entries.values()) {
    if (entry.reference === null) continue
    const source = entries.get(entry.reference)
    if (!source || source.reference !== null || source.place !== entry.place) {
      throw new Error('差分必须引用同一地点的底图')
    }
  }
  // The preview walks through the catalog. It never advances a game save.
  const ordered = [entries.get(first)!, ...bundle.backgrounds.filter(b => b.id !== first)]
  const changes = ordered.slice(1).map(({ id, place, reference }, i): BackgroundChange => {
    const from = ordered[i]
    // A catalog tour has no story suggesting a time skip or an adjacent doorway.
    const transition = from.place !== place ? 'travel' :
      (from.reference ?? from.id) === (reference ?? id) ? 'gradual' : 'cut'
    return { page: i + 2, background: id, transition }
  })
  const { frames } = bindBackgrounds(entries.keys(), first, ordered, changes)
  return {
    title: 'La Soleil · '+ (scene === 'la-soleil-sunday' ? '周日清晨' : '周五早晨') + ' · 背景预览',
    pages: frames.map(({ data: {id, title, condition, caption}, background, transition }) => ({
      id, turn: 1, player: '', speaker: title + ' · ' + condition,
      text: caption, silent: false, background: './assets/' + background + '.png',
      actors: [], motion: 'cut', transition
    }))
  }
}

export async function preview({scene, story}: {scene?: string; story?: string} = {}) {
  if (scene && story) throw new Error('一次只能选择一个预览来源')
  const data = story ? await json(story) :
    tour(await json(join(backgrounds, 'manifest.json')), scene ?? 'la-soleil-friday')
  const folder = await realpath(story ? join(dirname(resolve(story)), 'assets') : backgrounds)
  const items = new Map<string, PreviewAsset>()
  const { portraits } = readPortraitManifest(await json(join(content, 'assets/characters/v1/manifest.json')))
  installPortraits(portraits)
  const notice = await readFile(join(content, 'NOTICE.md'), 'utf8')
  items.set('/content.json', ['application/json; charset=utf-8', JSON.stringify({ portraits, notice })])
  const built = await bundle(true)
  items.set('/index.js', ['text/javascript; charset=utf-8', built.get('index.js')!])
  items.set('/ui.css', ['text/css; charset=utf-8', built.get('ui.css')!])
  for (const name of ['index.html', 'adv.css']) {
    const type = name.endsWith('.css') ? 'text/css' : 'text/html'
    items.set('/'+name, [type+'; charset=utf-8', await readFile(join(web,name))])
  }
  items.set('/', items.get('/index.html')!)
  items.set('/story.json', ['application/json; charset=utf-8', JSON.stringify(data)])
  const base = 'http://127.0.0.1/'
  const {pages} = readStory(data, base)
  for (const page of pages) {
    for (const src of [page.background, ...page.actors.map(a => a.src)]) {
      if (src === null) continue
      const {pathname, search, hash} = new URL(src)
      if (!/^\/assets\/[a-zA-Z0-9_-]+\.png$/.test(pathname) || search || hash) {
        throw new Error('预览图必须是 assets 目录下的 PNG')
      }
      if (items.has(pathname)) continue
      const actual = await realpath(join(folder, basename(pathname)))
      if (dirname(actual) !== folder) throw new Error('素材不能指向外部目录')
      const buf = await readFile(actual)
      requirePng(buf)
      items.set(pathname, ['image/png',buf])
    }
  }
  const server = createServer((req,res)=>{
    if (req.method !== 'GET' || !req.url || req.headers.host !== '127.0.0.1:'+localAddress(server).port)
      return res.writeHead(404).end()
    if (req.url === '/favicon.ico') return res.writeHead(204).end()
    const entry = items.get(req.url)
    if (!entry) return res.writeHead(404).end()
    res.writeHead(200, {
      'Content-Type':entry[0], 'Cache-Control':'no-store', 'X-Content-Type-Options':'nosniff',
      'Content-Security-Policy':"default-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"
    })
    res.end(entry[1])
  })
  return { server, url: await listenLocal(server) }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const {values}=parseArgs({options:{scene:{type:'string'},story:{type:'string'},help:{type:'boolean'}}})
  if (values.help) console.log('node scripts/adv-preview.ts [--scene la-soleil-friday|la-soleil-sunday | --story FILE]')
  else {
    const {url}=await preview(values)
    console.log('NEKOS ADV  '+url+'  (Ctrl+C 退出)')
  }
}
