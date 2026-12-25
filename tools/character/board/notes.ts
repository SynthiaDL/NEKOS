import fs from 'node:fs'
import path from 'node:path'
import { randomUUID } from 'node:crypto'
import { isPlainObject, requireNonEmptyString as text, validateRect } from '../contracts/manifest-boundary.ts'
import { createJsonOnce, readJson } from '../shared/files.ts'
import { ancestry, detailBounds, papers, type Question, type Thread, type Mark, type Answer } from './protocol.ts'
import { editionRoot, picture, type Library } from './library.ts'
import { decodePng, encodePng } from '../image/png.ts'
import { composite, crop } from '../image/alpha.ts'

function mark(lib: Library, value: unknown): Mark {
  if (!isPlainObject(value) || typeof value.image !== 'string' || !Object.hasOwn(lib.images, value.image))
    throw Error('标注未绑定画面')
  return { image: value.image, ...validateRect(value, lib.images[value.image], '标注') }
}

function message(value: unknown) {
  const s = text(value, '留言')
  if (s.length > 4000) throw Error('留言请限制在 4000 字内')
  return s
}

function question(lib: Library, raw: unknown): Question {
  if (!isPlainObject(raw) || typeof raw.paper !== 'string' || !Object.hasOwn(papers, raw.paper))
    throw Error('缺少查看背景')
  const pin = mark(lib, raw.mark)
  const beside = raw.beside
  if('blind' in raw && (raw.blind!==true||'parent' in raw||beside!==null))throw Error('独立读图不能携带既有讨论')
  if (beside !== null && (typeof beside !== 'string' || !Object.hasOwn(lib.images, beside) || beside === pin.image))
    throw Error('对照图无效')
  return { mark: pin, paper: raw.paper as Question['paper'], beside, text: message(raw.text),
    ...(raw.blind===true?{blind:true as const}:{}),
    ...('parent' in raw ? { parent: text(raw.parent, '追问来源') } : {}) }
}

function answer(lib: Library, raw: unknown, saved = false): Answer {
  if (!isPlainObject(raw) || !Array.isArray(raw.marks)) throw Error('回复缺少位置列表')
  const result: Answer = { text: message(raw.text), marks: raw.marks.map(m => mark(lib, m)) }
  if (saved && raw.source === 'codex') result.source = 'codex'
  return result
}

function entries(root: string) {
  return fs.readdirSync(path.join(root, 'notes')).filter(f => /^\d+\.json$/.test(f))
    .sort((a, b) => parseInt(a) - parseInt(b))
}

export function threads(root: string, lib: Library): Thread[] {
  const dir = path.join(root, 'notes')
  const answered = new Set<string>()
  const removed=new Set(lib.trash?.items.flatMap(t=>t.notes.map(n=>n.number)))
  return entries(root).filter(file=>!removed.has(parseInt(file))).map(file => {
    const raw = readJson(path.join(dir, file))
    if (!isPlainObject(raw) || raw.board !== lib.id || typeof raw.id !== 'string' ||
      !/^[\da-f-]{36}$/.test(raw.id) || typeof raw.time !== 'number') throw Error('讨论记录与工作台不匹配')
    const reply = path.join(dir, raw.id + '.reply.json')
    const q = question(lib, raw)
    if (q.parent && !answered.has(q.parent)) throw Error('无效的追问来源')
    const saved = fs.existsSync(reply) ? answer(lib, readJson(reply), true) : null
    if (saved) answered.add(raw.id)
    return { ...q, id: raw.id, number: parseInt(file), time: raw.time, example: raw.example === true, answer: saved }
  })
}

export function addQuestion(root: string, lib: Library, raw: unknown, example = false) {
  const note = { ...question(lib, raw), board: lib.id, id: randomUUID(), time: Date.now(), example }
  if (note.parent) ancestry(threads(root, lib), note.parent)
  const n = Math.max(lib.trash?.lastNote??0,parseInt(entries(root).at(-1) ?? '0')) + 1
  createJsonOnce(path.join(root, 'notes', n + '.json'), note)
  return note.id
}

function find(notes: Thread[], id: string) {
  const thread = notes.find(q => q.id === id)
  if (!thread) throw Error('当前工作台没有这条提问')
  return thread
}

export function respond(root: string, lib: Library, id: string, raw: unknown, source?: 'codex') {
  const thread = find(threads(root, lib), id)
  if (thread.answer) throw Error('该问题已回复')
  createJsonOnce(path.join(root, 'notes', thread.id + '.reply.json'), { ...answer(lib, raw), source })
}

// Map the centre only. Never turn a question or its projection into edit permission.
export function locate(root: string, lib: Library, pin: Mark) {
  const { projection } = lib.images[pin.image]
  if (!projection) return pin
  const [original, view] = pin.image.split('-')
  const { frame, boxTop } = projection
  const x = Math.floor(pin.left + pin.width / 2), y = Math.floor(pin.top + pin.height / 2)
  if (y >= boxTop || x < frame.left || y < frame.top || x >= frame.left + frame.width || y >= frame.top + frame.height)
    return null
  const decode = (file: string) => decodePng(fs.readFileSync(file))
  const clean = decode(path.join(editionRoot(root,lib,original), 'preview', original, 'blind', original, (Number(view) <= 2 ? 0 : 1) + '.png'))
  const screen = decode(picture(root, lib, pin.image))
  const i = 4 * (y * screen.width + x)
  if (clean.width !== screen.width || clean.height !== screen.height ||
      screen.rgba.subarray(i, i + 4).some((v, k) => v !== clean.rgba[i + k])) return null
  const art = decode(picture(root, lib, original))
  const left = Math.floor((x + 0.5 - frame.left) * art.width / frame.width)
  const top = Math.floor((y + 0.5 - frame.top) * art.height / frame.height)
  if (left < 0 || left >= art.width || top < 0 || top >= art.height ||
      art.rgba[4 * (top * art.width + left) + 3] <= 3) return null
  return { image: original, left, top, width: 1, height: 1 }
}

export function discussion(root: string, lib: Library, id: string) {
  const notes = threads(root, lib)
  const thread = find(notes, id), pin = thread.mark
  const history = ancestry(notes, thread.parent)
    .map(({number, text, mark, beside, answer}) => ({ number, text, mark, beside, answer }))
  return { thread, history, original: locate(root, lib, pin) }
}

function detail(root: string, lib: Library, thread: Thread, create: boolean) {
  const { mark: pin } = thread
  const current = decodePng(fs.readFileSync(picture(root, lib, pin.image)))
  const box = detailBounds(pin, current)
  // Opaque context avoids exposing hidden RGB as visible content to image readers.
  const background = thread.paper === 'black' ? 'black' : 'white'
  const file = path.join(root, 'notes', thread.id + '-' + background + '.png')
  const exists=fs.existsSync(file)
  if (!exists && !create) return {path:null,background,...box} as const
  const area = { width: box.width, height: box.height, rgba: crop(current, box) }
  const bytes = encodePng(box.width, box.height, composite(area, background).rgba)
  if (!exists) fs.writeFileSync(file, bytes, { flag: 'wx' })
  else if (!fs.readFileSync(file).equals(bytes)) throw Error('局部图已变化')
  return { path: file, background, ...box } as const
}

export function detailOf(root:string,lib:Library,thread:Thread) {
  const result=detail(root,lib,thread,true)
  if(!result.path)throw Error('无法准备局部图')
  return result
}

export function context(root: string, lib: Library, id: string, createDetail = true) {
  const data = discussion(root, lib, id)
  const { thread } = data
  const pin = thread.mark
  const images = lib.sheets.flatMap(sheet => sheet.views.filter(key =>
    key === pin.image || key === thread.beside || key === sheet.id)
    .map(key => ({
      key, name: sheet.name, reference: sheet.reference, ...lib.images[key], path: picture(root, lib, key),
      ...(sheet.reference || key !== sheet.id || sheet.views.length === 1 ? {} : {
        onWhite: path.join(editionRoot(root,lib,key), 'preview', key, 'white', key + '.png'),
        onBlack: path.join(editionRoot(root,lib,key), 'preview', key, 'black', key + '.png'),
      }),
    })))
  // The serving process alone may create a crop. A concurrent CLI reader
  // can still inspect the full picture and the exact selection coordinates.
  return { title: lib.name, ...data, detail:detail(root,lib,thread,createDetail), images }
}
