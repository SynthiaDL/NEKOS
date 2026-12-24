import fs from 'node:fs'
import path from 'node:path'
import { randomUUID } from 'node:crypto'
import { isDeepStrictEqual as equal } from 'node:util'
import { runIsolated } from '../agent/request.ts'
import type { RoleRunner } from '../agent/runner.ts'
import { readAgentSpec, promptOf } from '../config.ts'
import { isPlainObject } from '../contracts/manifest-boundary.ts'
import { outputCompiler } from '../contracts/output.ts'
import { composite } from '../image/alpha.ts'
import { decodePng, encodePng } from '../image/png.ts'
import { createJsonOnce, readJson } from '../shared/files.ts'
import { picture, directPicture, type Library } from './library.ts'
import { detailOf, discussion, respond, threads } from './notes.ts'
import { materials, modes, directViews, showDetail, type Job } from './protocol.ts'

const roleName = 'board_reply'
export function boardAgent() {
  const dir = import.meta.dirname
  return readAgentSpec(roleName, readJson(path.join(dir, 'codex.json')), dir, ['QUESTION', 'IMAGES'], outputCompiler())
}

function select(lib: Library, data: ReturnType<typeof discussion>, extra: unknown) {
  const { required, optional } = materials(lib.sheets, data.thread)
  optional.push(...directViews(lib.sheets,data.thread).map(d=>d.key))
  if (!Array.isArray(extra) || new Set(extra).size !== extra.length ||
      extra.some(key => typeof key !== 'string' || !optional.includes(key))) throw Error('附图未获选或重复')
  return required.concat(extra)
}

// Only the pictures selected at dispatch enter the isolated workspace.
// Flatten alpha before sending so invisible RGB cannot be read as scenery.
function prepare(root: string, lib: Library, data: ReturnType<typeof discussion>, keys: string[], dir: string,goal?:string) {
  const { thread, history, original } = data
  const detail=showDetail(lib.sheets,thread)?detailOf(root,lib,thread):undefined
  const files=detail?[detail.path]:[]
  const background=thread.paper==='black'?'black':'white'
  const raw=new Map(directViews(lib.sheets,thread).map(d=>[d.key,d]))
  const aliases=new Map<string,string>()
  const views = keys.map(key => {
    const frame=raw.get(key)
    if(frame){
      const img=decodePng(fs.readFileSync(directPicture(root,lib,frame.sheet,frame.index)))
      if(img.width!==frame.width||img.height!==frame.height)throw Error('直出尺寸变化')
      const file=path.join(dir,frame.sheet+'-raw-'+frame.index+'.png')
      fs.writeFileSync(file,encodePng(img.width,img.height,composite(img,background).rgba),{flag:'wx'})
      return {attachment:files.push(file),key,view:'直出',width:img.width,height:img.height,annotate:false}
    }
    const sheet = lib.sheets.find(s => s.views.includes(key))!
    const { width, height, projection } = lib.images[key]
    const source = decodePng(fs.readFileSync(picture(root, lib, key)))
    if (width !== source.width || height !== source.height) throw Error('原图尺寸变化')
    const file = path.join(dir, key + '.png')
    fs.writeFileSync(file, encodePng(width, height, composite(source, background).rgba), { flag: 'wx' })
    const alias=thread.blind?'image'+(aliases.size+1):key
    aliases.set(alias,key)
    if(thread.blind)return {attachment:files.push(file),key:alias,width,height}
    return { attachment: files.push(file), key, name: sheet.name, reference: sheet.reference,
      view: sheet.reference ? '参考图' : modes[sheet.views.indexOf(key)], width, height, projection }
  })
  const question = thread.blind?{mode:'first_impression'}:{ title: lib.name, history, text: thread.text, mark: thread.mark, beside: thread.beside,
    paper: thread.paper, original, goal }
  const images = { detail:detail?{attachment:1,image:views[0].key,left:detail.left,top:detail.top,
    width:detail.width,height:detail.height,background}:null, views }
  return { files, aliases,vars: { QUESTION: JSON.stringify(question), IMAGES: JSON.stringify(images) } }
}

type Active = { job: Job; controller: AbortController; done: Promise<void>; keys:string[] }

// A request represents one explicit click. Polling, loading an existing board
// and restarting the service never schedule jobs. An old retry cannot be reused.
export function boardReplies(root: string, lib: Library, runner: 'codex' | RoleRunner = 'codex') {
  const active = new Map<string, Active>()
  const stopped = new Map<string, Job>()
  const status = (id: string) => active.get(id)?.job ?? stopped.get(id)
  let closing = false

  async function run(data: ReturnType<typeof discussion>, keys: string[], job: Job, signal: AbortSignal,goal?:string) {
    const id = data.thread.id
    const dir = path.join(root, 'codex', job.attempt)
    let failure = '无法准备材料，请检查本地配置与图片。'
    let deadline: AbortSignal | undefined
    try {
      fs.mkdirSync(dir, {recursive:true})
      const { spec, output } = boardAgent()
      const { files, aliases, vars } = prepare(root, lib, data, keys, dir,goal)
      const prompt = promptOf(spec, vars)
      const schema = output.readSchema()
      deadline = AbortSignal.timeout(spec.timeoutSec * 1000)
      const stop = AbortSignal.any([signal, deadline])
      failure = 'Codex 调用失败，请检查本机登录、网络或额度。'
      const raw = await runIsolated(runner, {
        roleName, roleSpec: spec, prompt, logDir: dir, signal: stop, attachImages: files,
      }, () => {
        stop.throwIfAborted()
        createJsonOnce(path.join(dir, 'request.json'), { id, keys, model: spec.model, effort: spec.effort, prompt, schema })
      })
      stop.throwIfAborted()
      failure = '回复格式或标注位置无效，未写入。'
      const result = output.decode(JSON.parse(raw))
      if (!Array.isArray(result.marks) || result.marks.some(m => !isPlainObject(m) ||
          typeof m.image !== 'string' || !aliases.has(m.image))) throw Error('标注引用未发送的画面')
      result.marks=result.marks.map(m=>({...m,image:aliases.get(m.image)}))
      failure = '提问已有回复或内容发生变化，未覆盖。'
      if (!equal(data, discussion(root, lib, id))) throw Error('问题已变化')
      failure = '标注越界、回复为空或保存失败。'
      respond(root, lib, id, result, 'codex')
      stopped.delete(id)
    } catch (error) {
      if (signal.aborted) stopped.set(id, { ...job, state: 'cancelled', message: '已取消，提问已保留。' })
      else {
        if (deadline?.aborted) failure = 'Codex 超时，提问已保留。'
        if (isPlainObject(error) && error.code === 'ENOENT') failure = '找不到 Codex 或所需文件。'
        stopped.set(id, { ...job, state: 'failed', message: failure })
        console.error('立绘讨论失败', job.attempt, error instanceof Error ? error.message : failure)
      }
    }
  }

  return {
    uses(sheet:string) {
      return [...active.values()].some(a=>a.keys.some(key=>key===sheet||key.startsWith(sheet+'-')||key.startsWith('direct/'+sheet+'/')))
    },
    busy(id:string){return active.has(id)},
    list() {
      return threads(root, lib).map(n => n.answer || !status(n.id) ? n : { ...n, job: status(n.id) })
    },
    start(raw: unknown) {
      if (closing || !isPlainObject(raw) || typeof raw.id !== 'string' || raw.confirmed !== true)
        throw Error('请先确认发送本次提问和素材')
      const id = raw.id
      if (active.has(id) || raw.previous !== (stopped.get(id)?.attempt ?? null))
        throw Error('请求已在处理或已失效，请刷新')
      const data = discussion(root, lib, id)
      if (data.thread.answer) throw Error('该问题已回复')
      const keys = select(lib, data, raw.extra)
      const goal=raw.goal
      if(goal!==undefined&&(data.thread.blind||typeof goal!=='string'||
        goal!==lib.sheets.find(s=>s.views.includes(data.thread.mark.image))?.origin?.goal))
        throw Error('未确认本版目标或版本不匹配')
      const controller = new AbortController()
      const job: Job = { state: 'running', attempt: randomUUID(), message: 'Codex 正在看稿…' }
      const done = run(data, keys, job, controller.signal,goal).finally(() => active.delete(id))
      active.set(id, { job, controller, done, keys })
      return job
    },
    cancel(raw: unknown) {
      if (!isPlainObject(raw) || typeof raw.id !== 'string') throw Error('取消请求格式无效')
      const item = active.get(raw.id)
      if (!item || item.job.attempt !== raw.attempt) throw Error('本次调用已结束')
      item.job = { ...item.job, state: 'cancelling', message: '正在取消…' }
      item.controller.abort()
    },
    async close() {
      closing = true
      for (const item of active.values()) item.controller.abort()
      await Promise.all([...active.values()].map(item => item.done))
    },
  }
}
