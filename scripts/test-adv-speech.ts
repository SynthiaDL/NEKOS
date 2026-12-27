import assert from 'node:assert/strict'
import test from 'node:test'
import manifest from '../tests/fixtures/config/assets/characters/v1-internal/manifest.json' with {type:'json'}
import { readPortraitManifest } from './adv-portraits.ts'
import { installPortraits } from '../src/cli/repl/web/frontend/adv/portraits.ts'
import { pageText, reactionText } from '../src/cli/repl/web/frontend/adv/line.ts'
import { replayPages } from '../src/cli/repl/web/frontend/adv/pages.ts'
import { readStory, type Page } from '../src/cli/repl/web/frontend/adv/story.ts'
import { mouthAt, pageSpeech, plan } from '../src/cli/repl/web/frontend/adv/speech.ts'

test('省略号、拖音和短答保留停留，连续标点分别取最长停顿与最强重音', () => {
  for (const text of ['', ' ？！……「」', '…~♪', '👩‍🍳']) {
    assert.deepEqual(plan(text), {spans: [], speech: 0})
  }
  assert.deepEqual(plan('「……真的？」'), plan('...真的?'))
  assert.equal(plan('……真的？').spans[0].start, 570)
  assert.equal(plan('嗯').speech, 984)
  assert.equal(plan('嗯～').speech, plan('嗯').speech + 320)
  const [a, b, c] = plan('等！……？真的、吗').spans
  assert.deepEqual(a, plan('等！真的').spans[0])
  assert.equal(b.start - a.end, 670)
  assert.equal(c.start - b.end, 218)
  assert.deepEqual(plan('3.5元，1,250克。1，000').spans.map(s => s.count), [3, 5, 4])
  assert.deepEqual(plan('e\u0301𠀀'), plan('é甲'))
})

test('长句短合唇，开度始终在范围内，任意顺序采样都能复现各段和最后收口', () => {
  const long = '明天早晨我们一起到小河边散步然后沿着山路回来'
  assert.ok(plan(long).spans[0].contacts.length >= 4)
  const parts = ['', '好', '……', '「诶？！', '1.2', '哦～', long]
  for (const first of parts) for (const second of parts) for (const third of parts) {
    const text = first + second + third
    const { spans, speech } = plan(text)
    const again = plan(text)
    assert.deepEqual(again, { spans, speech })
    let previous = 0
    for (const span of spans) {
      assert.ok(previous < span.start && span.start < span.end && span.count > 0)
      assert.equal(mouthAt(spans, span.start), 0)
      assert.ok(mouthAt(spans, span.start + 100) > 0)
      for (const at of span.contacts) assert.equal(mouthAt(spans, span.start + at), 0)
      assert.equal(mouthAt(spans, span.end), 0)
      previous = span.end
    }
    assert.equal(previous, speech)
    for (let ms = speech + 100; ms >= -50; ms -= 17) {
      const value = mouthAt(spans, ms)
      assert.ok(Number.isFinite(value) && value >= 0 && value <= 5)
      assert.equal(value, mouthAt(again.spans, ms))
      if (!spans.some(s => ms > s.start && ms < s.end)) assert.equal(value, 0)
    }
  }
})

const { portraits } = readPortraitManifest(manifest)
installPortraits(portraits)
function line(body: string) {
  const rows = replayPages({turns: [{turn: 1, input: '', body, direction: [{
    camera: 'normal', cue: 'look', actors: [
      {id: 'shigure', x: 30, focus: false, expression: null},
      {id: 'maple', x: 70, focus: true, expression: null}
    ]
  }]}]})
  return readStory({title: '测试', pages: rows}, 'http://localhost/').pages[0]
}
const speech = (page: Page) => pageSpeech(page, pageText(page))

test('先用原文定位别名署名的对白，再规范化估时，不受动作重字、聚焦或历史输入影响', () => {
  const suffix = '……e\u0301到了。'
  const page = line('水无月时雨：*👋' + suffix + '*  ' + suffix)
  const expected = {id: 'shigure', offset: ('（👋' + suffix + '）  ').length, ...plan('……é到了。')}
  assert.deepEqual(speech(page), expected)
  assert.deepEqual(speech({...page, player: '时雨', speaker: '时雨'}), expected)
  assert.equal(reactionText(page), '  ' + suffix)
  assert.equal(pageText(page).slice(expected.offset), suffix)
})

test('只驱动唯一署名且入镜的正文发言者，不按演员 ID、焦点或页码猜测', t => {
  const page = line('时雨：*笑*早安。')
  for (const patch of [
    {origin: 'input'}, {origin: undefined}, {silent: true}, {speaker: null},
    {speaker: 'shigure'}, {speaker: '时'}, {speaker: '香草'}, {actors: page.actors.slice(1)}
  ] satisfies Partial<Page>[]) assert.equal(speech({...page, ...patch}), undefined)
  t.after(() => installPortraits(portraits))
  const ambiguous = structuredClone(portraits)
  ambiguous.actors[0].aliases.push('时雨')
  installPortraits(ambiguous)
  assert.equal(speech(page), undefined)
})

test('旁白、标题、纯动作、无声标点与混合标记不生成口型，也不改显示和表情锚点', () => {
  for (const text of ['[铃响。]', '### 时间：2026-12-25T12:34Z', '*起身*', '*摇头*……',
    '*点头*[她走来。]', '*回头*等等。*摆手*再见。', '*笑*好。[门关上了。]']) {
    const page = {...line('时雨：*笑*早安。'), text}
    const before = [pageText(page), reactionText(page)]
    assert.equal(speech(page), undefined, text)
    assert.deepEqual([pageText(page), reactionText(page)], before)
  }
})
