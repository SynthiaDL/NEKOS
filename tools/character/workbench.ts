import fs from 'node:fs'
import path from 'node:path'
import { createServer } from 'node:http'
import { randomUUID } from 'node:crypto'
import { parseArgs } from 'node:util'
import { pathToFileURL } from 'node:url'
import { createLibrary, openLibrary, picture, directPicture, rememberScene, editionRoot } from './board/library.ts'
import { sourceSheet } from './board/version-data.ts'
import { downloadName } from './board/protocol.ts'
import { loadPreview } from './design/brief.ts'
import { addQuestion, threads, context, respond } from './board/notes.ts'
import { boardReplies } from './board/codex.ts'
import { workroom, importTrial } from './board/work.ts'
import { claimDirectory, DirectoryBusy, pageOwner } from './board/ownership.ts'
import { master } from './board/paint.ts'
import { readJson, sameFile } from './shared/files.ts'
import { listenLocal, localAddress, type PreviewAsset } from '../../scripts/preview-server.ts'
import { isPlainObject, resolveSafeRelativePath } from './contracts/manifest-boundary.ts'

export async function serveBoard(root: string, port = 0,
  runner: Parameters<typeof boardReplies>[2] = 'codex',
  options: Parameters<typeof workroom>[2] = {}) {
  root = fs.realpathSync(root)
  const release = await claimDirectory(root)
  try {
    return await startBoard(root, port, runner, options, release)
  } catch (error) {
    release()
    throw error
  }
}

async function startBoard(root: string, port: number, runner: Parameters<typeof boardReplies>[2],
  options: Parameters<typeof workroom>[2], release: () => void) {
  const owner = pageOwner()
  let closing: Promise<void> | undefined
  const lib = openLibrary(root)
  const replies = boardReplies(root, lib, runner)
  const room = workroom(root, lib, { ...options, runner },replies)
  const { bundle } = await import('../../scripts/build-web.ts')
  const app = await bundle('art-board')
  const assets = new Map<string, PreviewAsset>([
    ['/', ['text/html', fs.readFileSync(new URL('board/index.html', import.meta.url))]],
    ['/index.js', ['text/javascript', app.get('index.js')!]],
    ['/ui.css', ['text/css', app.get('ui.css')!]],
  ])
  const server = createServer(async (req, res) => {
    if (closing || !server.listening) return res.writeHead(503).end()
    const host = '127.0.0.1:' + localAddress(server).port
    res.setHeader('Cache-Control', 'no-store')
    res.setHeader('X-Content-Type-Options', 'nosniff')
    res.setHeader('Cross-Origin-Resource-Policy', 'same-origin')
    res.setHeader('Content-Security-Policy', "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'")
    if (!req.url || req.headers.host !== host || (req.headers.origin && req.headers.origin !== 'http://' + host))
      return res.writeHead(403).end()
    const json = (obj: unknown, status = 200) => res.writeHead(status, {'Content-Type':'application/json; charset=utf-8'}).end(JSON.stringify(obj))
    const token = typeof req.headers['x-page'] === 'string' ? req.headers['x-page'] : undefined
    const inactive = () => {
      res.setHeader('X-Page-Inactive','1')
      const challenge=owner.challenge()
      if(challenge)res.setHeader('X-Replace',challenge)
      return json({error:'请先在此页面接管工作台。'},req.method==='GET'?200:409)
    }
    try {
      if (req.method === 'POST' && (req.url === '/enter' || req.url === '/leave')) {
        if (req.headers.origin !== 'http://' + host || req.headers['x-workbench'] !== 'page')
          return res.writeHead(403).end()
        if (req.url === '/leave') {
          owner.release(token)
          return res.writeHead(204).end()
        }
        const replace = req.headers['x-replace']
        const grant = owner.claim(typeof replace === 'string' ? replace : undefined)
        if (!grant.token) return json(grant)
        return json({token:grant.token, library:{id:lib.id,name:lib.name,...room.status(),
          path:path.relative(process.cwd(),root).replaceAll('\\','/') || '.'}})
      }
      if (req.method === 'GET') {
        if (req.headers['x-board'] === lib.id && !owner.holds(token)) return inactive()
        if (req.url === '/work' && req.headers['x-board'] === lib.id) return json(room.status())
        if (req.url === '/snapshot' && req.headers['x-board'] === lib.id) return json({work:room.status(),notes:replies.list()})
        if (req.url === '/notes' && req.headers['x-board'] === lib.id) return json(replies.list())
        if (req.url === '/favicon.ico') return res.writeHead(204).end()
        const evidence=/^\/(direct|commission)\/(v[1-9]\d*)(?:\/([1-9]\d*))?$/.exec(req.url)
        if(evidence){
          const [,kind,id,n]=evidence
          const origin=sourceSheet(lib,id).origin
          if(!origin||origin.kind==='mix'||origin.kind==='direct')return res.writeHead(404).end()
          const image=kind==='direct'
          if(image?!n||!origin.capture?.frames[Number(n)-1]:n||req.headers['x-board']!==lib.id)
            return res.writeHead(404).end()
          if(image&&req.headers['x-board']===lib.id){
            const {token,bytes}=room.previewDirect(id,Number(n))
            return res.writeHead(200,{'Content-Type':'image/png','X-Preview':token}).end(bytes)
          }
          const file=image?directPicture(root,lib,id,Number(n)):
            resolveSafeRelativePath(root,'editions/'+id+'/commission.txt','版本记录').absolute
          return res.writeHead(200,{'Content-Type':image?'image/png':'text/plain; charset=utf-8'}).end(fs.readFileSync(file))
        }
        const key = req.url.slice('/image/'.length)
        if (req.url.startsWith('/image/') && Object.hasOwn(lib.images,key)) {
          const png = fs.readFileSync(picture(root,lib,key))
          return res.writeHead(200, { 'Content-Type': 'image/png' }).end(png)
        }
        const xcf = /^\/master\/(v[1-9]\d*)$/.exec(req.url)
        if (xcf) {
          const bytes = fs.readFileSync(master(root,lib,xcf[1]))
          const filename=encodeURIComponent(downloadName(sourceSheet(lib,xcf[1]),'xcf'))
            .replace(/['()*]/g,c=>'%'+c.charCodeAt(0).toString(16))
          return res.writeHead(200, { 'Content-Type': 'application/octet-stream',
            'Content-Disposition':'attachment; filename="'+xcf[1]+'.xcf"; filename*=UTF-8\'\''+filename }).end(bytes)
        }
        const asset = assets.get(req.url)
        if (asset) return res.writeHead(200, { 'Content-Type': asset[0] + '; charset=utf-8' }).end(asset[1])
      }
      if (req.method === 'POST' && ['/ask','/codex','/cancel','/create','/brief','/record','/stop','/mix','/adopt','/rename','/save-direct','/removal-plan','/remove'].includes(req.url)) {
        if (req.headers.origin !== 'http://' + host || req.headers['content-type'] !== 'application/json' ||
            req.headers['x-board'] !== lib.id) return res.writeHead(403).end()
        if (!owner.holds(token)) return inactive()
        const chunks = []
        let size = 0
        for await (const chunk of req) {
          size += chunk.length
          const max=req.url==='/create'||req.url==='/brief'||req.url==='/remove'?196608:32768
          if (size > max) return res.writeHead(413).end()
          chunks.push(chunk)
        }
        // A takeover can happen while the body is still arriving.
        if (closing || !server.listening || !owner.holds(token)) return inactive()
        const raw = JSON.parse(Buffer.concat(chunks).toString('utf8'))
        if (req.url === '/removal-plan') return json(room.previewRemoval(raw))
        if (req.url === '/remove') return json({work:room.remove(raw),notes:replies.list()})
        if (req.url === '/brief') return json(room.preview(raw))
        if (req.url === '/record') return json(room.record(raw))
        if (req.url === '/create') return json(room.start(raw),202)
        if (req.url === '/adopt') return json(room.adopt(raw))
        if (req.url === '/rename') return json(room.rename(raw))
        if (req.url === '/stop') { room.cancel(raw?.id); return json(room.status()) }
        if (req.url === '/mix'||req.url==='/save-direct') {
          const ac = new AbortController()
          res.once('close',()=>ac.abort())
          if(req.url==='/save-direct')return json(await room.saveDirect(raw,ac.signal),200)
          const {bytes,token} = await room.mix(raw,ac.signal)
          return res.writeHead(200, {'Content-Type':'image/png','X-Preview':token}).end(bytes)
        }
        if (req.url === '/codex') return json(replies.start(raw), 202)
        if (req.url === '/cancel') {
          replies.cancel(raw)
          return json({cancelled:true})
        }
        return json({ id: addQuestion(root, lib, raw) }, 201)
      }
      res.writeHead(404).end()
    } catch (error) {
      if (res.destroyed) return
      if (req.url === '/mix') return json({error:'组合预览失败，请检查图层、工作室配置和授权范围。'},400)
      if (error instanceof Error && 'code' in error && error.code) return json({error: '工作台文件不可用，请检查本地目录'}, 500)
      json({error: error instanceof SyntaxError ? '无效的提问' : error instanceof Error ? error.message : String(error)}, 400)
    }
  })
  const url = await listenLocal(server, port)
  const close = () => closing ??= Promise.allSettled([replies.close(), room.close()])
    .then(results => {
      for (const result of results) if (result.status === 'rejected') throw result.reason
    }).finally(release)
  server.once('close', () => { void close().catch(error=>console.error('工作台关闭失败',error)) })
  return { server, url, shutdown: async () => {
    server.close()
    server.closeAllConnections()
    await close()
  } }
}

export async function prepareBoard(args: string[], {cwd=process.cwd(),views,signal}: {
  cwd?: string; views?: Parameters<typeof createLibrary>[2]; signal?: AbortSignal
} = {}) {
  const {values,positionals}=parseArgs({args,allowPositionals:true,options:{
    from:{type:'string',multiple:true},port:{type:'string',multiple:true},
  }})
  if(positionals.length>2||(values.from?.length ?? 0)>1||(values.port?.length ?? 0)>1||
      (values.port&&positionals.length===2))throw Error('工作目录、素材来源和端口各只能指定一次')
  const [folder,number]=positionals
  const port=values.port?.[0]??number
  if(port!==undefined&&(!/^\d+$/.test(port)||Number(port)>65535))throw Error('端口应为 0 到 65535 之间的整数')
  const from=values.from?.[0]
  if(!folder&&!from)throw Error('请给出工作台目录，或用 --from 指定素材来源')
  if(from!==undefined&&!from.trim())throw Error('素材来源不能为空')
  const root=folder?path.resolve(cwd,folder):path.resolve(cwd,'worklog','art-boards',randomUUID())
  if(fs.lstatSync(root,{throwIfNoEntry:false})){
    if(!fs.existsSync(path.join(root,'library.json')))
      throw Error('目录已存在且不是工作台，未写入任何文件。请用 --from 指定素材来源并选择新的工作目录')
    return {root,port:Number(port??0),created:false}
  }
  if(!from)throw Error('工作台目录不存在。可加 --from 指定素材来源并初始化')
  await createLibrary(path.resolve(cwd,from),root,views,signal)
  return {root,port:Number(port??0),created:true}
}

async function main([cmd, ...rest]: string[]) {
  const [folder,...args]=rest
  if (cmd === '--help' || !cmd) {
    console.log(`立绘工作台 · 从仓库根目录运行 npm run art -- 加以下命令
  init <新目录> <来源>             保存原图和实机快照，需要本机浏览器
  serve <目录> [端口] [--from <来源>]  打开工作台，加 --from 后若目录不存在则先创建
  serve --from <来源> [--port <端口>]  在 worklog/art-boards 下新建独立工作台并启动
  import-trial <目录> <清单.json>  本地核验并追加已有分层试画，使用前请停服
  bind-preview <目录> <图号> <预览.json>  为缺少取景资料的旧版本补存预览委托
  list <目录>                     列出问题及回复
  read <目录> <问题ID>            读取本次提问的图片路径、局部图与原图位置
  reply <目录> <问题ID> "回复" [图号,x,y[,宽,高] ...]
每个目录只允许一个写入者。导入、补存和回复前请先停服。页面可明确接管，进行中的任务继续执行。
来源可为工作台素材清单 board.json 或含 manifest.json 的角色目录。已有工作台只打开，不重新导入。Ctrl+C 退出。
位置使用对应图左上角起算的像素。可在不同图片上分别标注。
网页确认询问、试画或生成才发送选定材料并消耗额度。试画与图层合成需要本机 GIMP。采用只更新工作底稿。`)
    return
  }
  if (cmd==='serve'||cmd==='init') {
    if(cmd==='init'&&(!folder||args.length!==1))throw Error('init 需要新目录和素材来源')
    const controller=new AbortController()
    const cancel=()=>controller.abort()
    process.once('SIGINT',cancel)
    process.once('SIGTERM',cancel)
    try {
      if(cmd==='init'){
        const root=path.resolve(folder)
        await createLibrary(path.resolve(args[0]),root,undefined,controller.signal)
        console.log('已创建工作台',root)
        return
      }
      const {root,port,created}=await prepareBoard(rest,{signal:controller.signal})
      console.log(created?'已创建工作台':'使用已有工作台',root)
      const {url,shutdown}=await serveBoard(root,port)
      if(controller.signal.aborted)return await shutdown()
      process.once('SIGINT',shutdown)
      process.once('SIGTERM',shutdown)
      console.log('NEKOS 立绘工作台  '+url+'  (Ctrl+C 退出)')
    } finally {
      process.removeListener('SIGINT',cancel)
      process.removeListener('SIGTERM',cancel)
    }
    return
  }
  if (!folder) throw Error('请给出工作台目录')
  const root = fs.realpathSync(folder)
  if (cmd === 'list' && !args.length) return console.log(JSON.stringify(threads(root, openLibrary(root)), null, 2))
  if (!['read','reply','import-trial','bind-preview'].includes(cmd)) throw Error('命令或参数无效，请用 --help 查看用法')
  const release = await claimDirectory(root).catch(error => {
    if (cmd === 'read' && error instanceof DirectoryBusy) return undefined
    throw error
  })
  try {
    if (cmd === 'read' && args.length === 1)
      return console.log(JSON.stringify(context(root, openLibrary(root), args[0], !!release), null, 2))
    if (!release) throw Error('read 需要问题编号')
    await writeBoard(cmd,root,args)
  } finally {
    release?.()
  }
}

async function writeBoard(cmd:string,root:string,args:string[]) {
  const lib = openLibrary(root)
  if (cmd === 'bind-preview' && args.length === 2) {
    const source = sourceSheet(lib,args[0])
    const preview = loadPreview(path.resolve(args[1]))
    const dir = editionRoot(root,lib,source.id)
    const png = picture(root,lib,source.id)
    if (!sameFile(png,preview.image)) throw Error('预览委托的底稿与工作台版本不符')
    if (source.views.length < 5) throw Error('请从有实机截图的原始版本补存取景资料')
    rememberScene(dir, source.id, preview)
    return
  }
  if (cmd === 'import-trial' && args.length === 1) {
    const manifest = path.resolve(args[0])
    const item = readJson(manifest)
    if (!isPlainObject(item)) throw Error('无效的试画清单')
    const file = (key: string,ext: string) => resolveSafeRelativePath(path.dirname(manifest),item[key],key,{allowedExtensions:[ext]}).absolute
    const id = await importTrial(root,lib,item,{file:file('png','.png'),xcf:file('xcf','.xcf'),summary:'从本机导入分层试画'},new AbortController().signal)
    console.log('已追加分层试画',id)
    return
  }
  if (cmd === 'reply' && args.length >= 2) {
    const [id, text, ...points] = args
    const marks = points.map(p => {
      const [image, ...coords] = p.split(',')
      if (![2, 4].includes(coords.length) || coords.some(v => !/^\d+$/.test(v))) throw Error('标注需要图号与像素坐标')
      const [left, top, width = 1, height = 1] = coords.map(Number)
      return { image, left, top, width, height }
    })
    respond(root, lib, id, {text, marks})
    console.log('已回复', id)
    return
  }
  throw Error('命令或参数无效，请用 --help 查看用法')
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main(process.argv.slice(2)).catch(error => { console.error(error.message); process.exitCode = 1 })
