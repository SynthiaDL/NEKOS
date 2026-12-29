import assert from 'node:assert/strict'
import test, { type TestContext } from 'node:test'
import manifestFixture from '../tests/fixtures/config/assets/characters/v1-internal/manifest.json' with { type: 'json' }
import { readPortraitManifest } from './adv-portraits.ts'
import { installPortraits } from '../src/cli/repl/web/frontend/adv/portraits.ts'
import { formatTime, dialogue, formatLine, playerAction } from '../src/cli/repl/web/frontend/format.ts'
import { pageId } from '../src/cli/repl/web/frontend/adv/paragraphs.ts'
import { replayPages } from '../src/cli/repl/web/frontend/adv/pages.ts'
import { createPlayback } from '../src/cli/repl/web/frontend/adv/playback.ts'
import { readStory, type Page } from '../src/cli/repl/web/frontend/adv/story.ts'
import type { Move, PoseState } from '../src/cli/repl/web/frontend/adv/staging.ts'
import { positionText, textPosition } from '../src/cli/repl/web/frontend/reading-position.ts'

installPortraits(readPortraitManifest(manifestFixture).portraits)

test('保留剧情时区，无法识别的日期与正文按原文展示', () => {
  const local = '2026-02-16T01:02:03.456+09:00'
  assert.equal(formatTime(local), '2 月 16 日 01:02')
  assert.equal(formatLine('### 时间：' + local), formatTime(local))
  assert.equal(formatTime('2026-10-21T23:45:01Z'), '10 月 21 日 23:45')
  for (const line of ['今晚', '### 时间：明天', '[未完', '2 * 3 = 6', '[]']) {
    assert.equal(formatLine(line), line)
  }
})

test('仅在展示时处理旁白和动作，保留原始分页和显式说话人', () => {
  const body = '[晚风。\n\n门开了。]\n店员：*点头*欢迎。'
  const pages = replayPages({turns:[{turn:2, input:'甲：早安。', body}]})
  assert.deepEqual(pages.map(p => p.id), [pageId(2, 'input', 0), pageId(2, 'body', 0), pageId(2, 'body', 1)])
  assert.equal(formatLine(pages[1].text), '晚风。\n\n门开了。')
  assert.equal(pages[1].text, '[晚风。\n\n门开了。]')
  assert.deepEqual(dialogue('店员：*点头*欢迎。'), {speaker:'店员', text:'*点头*欢迎。'})
  assert.equal(formatLine('店员：*点头*欢迎。'), '店员：（点头）欢迎。')
  assert.equal(formatLine(pages[2].text), '（点头）欢迎。')
  assert.equal(dialogue('注：这是提示。').speaker, null)
})

test('仅将独立方括号段落视作玩家动作，台词、链接与存档原文保持原样', () => {
  const action = '  [轻轻推开门。\n听了听走廊的动静。] '
  assert.equal(playerAction(action), '轻轻推开门。\n听了听走廊的动静。')
  assert.equal(replayPages({turns:[{turn:1, input:action, body:'你好。'}]})[0].text, action)
  for (const line of ['[]', '[ ]', '没有括号', '甲：[原文]', '[台词]也要保留。', '这是[示例]', '[链接](地址)',
    '[A] [B]', '[[不要拆]]', '[没有结束', '*没有改写*', '### 时间：2026-10-21T23:45:01Z']) {
    assert.equal(playerAction(line), null)
  }
})

test('长段落按阅读比例恢复，加载旧页后保持同段位置，最新一轮从标题开始', () => {
  const collection = <T>(...items: T[]) => Object.assign(items, {item:(index: number) => items[index]})
  const scroll = {scrollTop:180, clientHeight:100, scrollHeight:500, getBoundingClientRect:()=>({top:50})}
  function box(y: number, height: number, dataset: Record<string,string>) {
    return {dataset, y, height, getBoundingClientRect() {
      const top = this.y + 50 - scroll.scrollTop
      return {top, bottom:top + this.height, height:this.height}
    }}
  }
  const first = box(0, 100, {turn:'1'}), second = box(100, 400, {turn:'2'})
  const line = box(140, 200, {storyPage:'2-0'}), last = box(360, 140, {storyPage:'2-1'})
  Object.assign(second, { getElementsByTagName: () => collection(line, last) })
  const elements = new Map([['turn-2',second],['story-2-0',line]])
  const story = Object.assign(scroll, {
    getElementsByClassName: () => collection(first, second),
    ownerDocument: { getElementById: (id: string) => elements.get(id) }
  }) as unknown as HTMLElement
  const saved = textPosition(story)
  assert.deepEqual(saved, {turn:2, page:'2-0', offset:.2, end:false, scroll:180})
  line.height = 300
  line.y += 500
  positionText(story, saved)
  assert.equal(story.scrollTop, 700)
  positionText(story, {turn:2})
  assert.equal(story.scrollTop, 88)
  positionText(story, {turn:0})
  assert.equal(story.scrollTop, 0)
})

function setupReplyPlayback(t: TestContext) {
  const base = 'http://localhost:3000/'
  class FakeImage {
    src = ''
    className = ''
    hidden = false
    dataset: Record<string, string> = {}
    style = { left: '', zIndex: '', translate: '', transform: '', transformOrigin: '', opacity: '', setProperty(name: string, value: string) { Reflect.set(this, name, value) } }
    classList = { contains: (key: string) => this.className.split(' ').includes(key) }
    get parentElement(): unknown { return art.children.includes(this) ? art : null }
    decode() { return Promise.resolve() }
    removeAttribute() { this.src = '' }
    remove() { art.children = art.children.filter(el => el !== this) }
  }
  const art = {
    children: [] as FakeImage[],
    style: { setProperty() {} },
    offsetWidth: 1280,
    replaceChildren(fragment: { nodes: FakeImage[] }) { this.children = fragment.nodes }
  }
  let frame: FrameRequestCallback | undefined
  let now = 0
  t.mock.method(performance, 'now', () => now)
  const globals = {
    Image: FakeImage,
    document: {
      baseURI: base,
      hidden: false,
      createDocumentFragment: () => ({ nodes: [] as FakeImage[], append(el: FakeImage) { this.nodes.push(el) } }),
      createTextNode: () => ({ text: '', appendData(s: string) { this.text += s } })
    },
    requestAnimationFrame: (cb: FrameRequestCallback) => { frame = cb; return 1 },
    cancelAnimationFrame: () => { frame = undefined }
  }
  for (const [name, value] of Object.entries(globals)) {
    const prior = Object.getOwnPropertyDescriptor(globalThis, name)
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true })
    t.after(() => {
      if (prior) Object.defineProperty(globalThis, name, prior)
      else Reflect.deleteProperty(globalThis, name)
    })
  }
  const words = {
    clientHeight: 80, scrollHeight: 80, scrollTop: 0, firstChild: { text: '' },
    replaceChildren(child: { text: string }) { this.firstChild = child }
  }
  const step = (ms: number) => {
    const cb = frame
    frame = undefined
    now += ms
    cb?.(now)
  }
  return { base, art, element: art as unknown as HTMLElement, words, step }
}

test('回复模式带走位动作时播放完整走位时长且先显正文，无走位动作时立即落位', t => {
  const { base, element, words, step } = setupReplyPlayback(t)
  const emptyPose: PoseState = { playerNear: null, nearPlayer: [], facing: null, pan: 0, leaning: [] }
  const nearPose: PoseState = { ...emptyPose, nearPlayer: ['vanilla'] }
  const vanilla = { id: 'vanilla', src: base + 'api/adv/actors/v1/vanilla.png', x: 50, focus: true, expression: null }
  const move: Move = { p: 1, op: 'enter_toward', who: 'vanilla', to: '玩家', side: 'right', evidence: '迎上来' }

  const initial: Page = readStory({
    title: '回复走位',
    pages: [{
      id: '1-0', turn: 1, origin: 'body', player: '', speaker: null, silent: false,
      text: '[门开了。]', motion: 'cut', background: null,
      camera: 'empty', cue: 'hold', action: null, actors: [],
      staging: { before: [], start: emptyPose, state: emptyPose, lens: 0, moves: [] }
    }]
  }, base).pages[0]

  const reader = createPlayback('回复走位', [initial], {
    words: words as unknown as HTMLElement, art: element,
    speed: () => 'slow', reduced: () => false, paused: () => false, visible: () => true,
    showText() {}, onPage() {}, onAuto() {}, onComplete() {}, onOverflow() {}
  })
  reader.start(0, undefined, true)
  assert.equal(reader.bookmark().complete, true)

  // Reply page WITH staging.moves.length > 0 shows full text immediately, but plays choreography (~1000ms) instead of finishing immediately.
  reader.append([{
    id: '2-input-0', turn: 2, origin: 'input', player: '', speaker: '嘉祥', silent: false,
    text: '早安，香草迎上来了。', motion: 'step', background: null,
    camera: 'normal', cue: 'enter', action: null, actors: [vanilla],
    staging: { before: [], start: emptyPose, state: nearPose, lens: 1, moves: [move] }
  }], 'reply')
  assert.equal(reader.current(), '2-input-0')
  assert.equal(words.firstChild.text, '早安，香草迎上来了。')
  assert.equal(reader.bookmark().complete, false)
  step(500)
  assert.equal(reader.bookmark().complete, false)
  step(1000)
  assert.equal(reader.bookmark().complete, true)

  // Reply page WITHOUT staging moves (moves: []) still settles immediately.
  reader.append([{
    id: '3-input-0', turn: 3, origin: 'input', player: '', speaker: '嘉祥', silent: false,
    text: '谢谢。', motion: 'cut', background: null,
    camera: 'normal', cue: 'hold', action: null, actors: [vanilla],
    staging: { before: ['vanilla'], start: nearPose, state: nearPose, lens: 1, moves: [] }
  }], 'reply')
  assert.equal(reader.current(), '3-input-0')
  assert.equal(words.firstChild.text, '谢谢。')
  assert.equal(reader.bookmark().complete, true)
  reader.destroy()
})
