import assert from 'node:assert/strict'
import test from 'node:test'
import manifest from '../tests/fixtures/config/assets/characters/v1-internal/manifest.json' with {type:'json'}
import { readPortraitManifest } from './adv-portraits.ts'
import { installPortraits } from '../src/cli/repl/web/frontend/adv/portraits.ts'
import { graphemeEnds, inputLine, pageText, reactionText } from '../src/cli/repl/web/frontend/adv/line.ts'
import { replayPages } from '../src/cli/repl/web/frontend/adv/pages.ts'
import { readStory, type Page } from '../src/cli/repl/web/frontend/adv/story.ts'
import { mouthAt, pageSpeech, phraseTime, plan } from '../src/cli/repl/web/frontend/adv/speech.ts'

function curve(text: string) {
  return plan(text).spans.map(({ends: _, ...span}) => span)
}

test('省略号、拖音和短答保留停留，连续标点分别取最长停顿与最强重音', () => {
  for (const text of ['', ' ？！……「」', '…~♪', '👩‍🍳']) {
    assert.deepEqual(plan(text), {spans: [], speech: 0})
  }
  assert.deepEqual(curve('「……真的？」'), curve('...真的?'))
  assert.equal(plan('……真的？').spans[0].start, 570)
  assert.equal(plan('嗯').speech, 984)
  assert.equal(plan('嗯～').speech, plan('嗯').speech + 320)
  const [a, b, c] = plan('等！……？真的、吗').spans
  assert.deepEqual(a, plan('等！真的').spans[0])
  assert.equal(b.start - a.end, 670)
  assert.equal(c.start - b.end, 218)
  assert.deepEqual(plan('3.5元，1,250克。1，000').spans.map(s => s.count), [3, 5, 4])
  assert.deepEqual(curve('e\u0301𠀀'), curve('é甲'))
})

test('原字素映射保留组合字符和代理对的显示边界，不改变口型与合唇', () => {
  const { spans, speech } = plan('……e\u0301一，𠀀好～？！')
  const [a, b] = spans
  assert.deepEqual(a.ends, [4, 5])
  assert.deepEqual(b.ends, [8, 9])
  assert.equal(phraseTime(spans, 0, 2), undefined)
  assert.equal(phraseTime(spans, 2, 4), (a.start + a.end) / 2)
  assert.equal(phraseTime(spans, 2, 6), a.end)
  assert.equal(phraseTime(spans, 5, 6), undefined)
  assert.equal(phraseTime(spans, 4, 8), (b.start + b.end) / 2)
  assert.equal(phraseTime(spans, 8, 12), speech)
  assert.equal(phraseTime(spans, 9, 12), undefined)
  assert.deepEqual([a.start, a.end, b.start, b.end, b.contacts], [570, 1211, 1517, 2623, [694]])
  const samples = [690, 900, 1200, 1730, 1850, 1970, 2211, speech]
  assert.deepEqual(samples.map(ms => +mouthAt(spans, ms).toFixed(6)),
    [2.524837, 2.66391, 0.082043, 3.558181, 3.667548, 3.267118, 0, 0])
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
    camera: 'normal', cue: 'hold', action: 'lift', actors: [
      {id: 'shigure', x: 30, focus: false, expression: null},
      {id: 'maple', x: 70, focus: true, expression: null}
    ]
  }]}]})
  return readStory({title: '测试', pages: rows}, 'http://localhost/').pages[0]
}
function speech(page: Page) {
  const text = pageText(page)
  return pageSpeech(page, text, graphemeEnds(text))
}

test('先用原文定位别名署名的对白，再规范化估时，不受动作重字、聚焦或历史输入影响', () => {
  const suffix = '……e\u0301到了。'
  const page = line('水无月时雨：*👋' + suffix + '*  ' + suffix)
  const offset = ('（👋' + suffix + '）  ').length
  const expected = {id: 'shigure', offset, ...plan('……é到了。')}
  expected.spans[0].ends = [offset + 4, offset + 5, offset + 6]
  assert.deepEqual(speech(page), expected)
  assert.deepEqual(speech({...page, player: '时雨', speaker: '时雨'}), expected)
  assert.equal(reactionText(page), '  ' + suffix)
  assert.equal(pageText(page).slice(expected.offset), suffix)
  assert.equal(phraseTime(expected.spans, 0, offset), undefined)
  assert.equal(phraseTime(expected.spans, offset + 4, offset + 6), expected.speech)
})

test('有听者反应时，镜外、路人和玩家署名只提供时钟，不为玩家或画外音开口', () => {
  const page = line('香草：*笑*早安。')
  const actors = page.actors.map(actor => actor.id === 'maple' ?
    {...actor, expression: {initial: 'neutral', initial_eye: null, after: [{phrase: '早安', target: 'smile', eye: null}]}} : actor)
  for (const named of [page, line('店员：*点头*早安。'), {...page, ...inputLine('时雨: 早安。')}]) {
    assert.equal(speech(named), undefined)
    const timeline = speech({...named, actors})
    assert.ok(timeline)
    assert.equal(timeline.id, undefined)
    assert.equal(timeline.speech, plan('早安。').speech)
    assert.equal(phraseTime(timeline.spans, timeline.offset, timeline.offset + 2), timeline.speech)
  }
  for (const patch of [inputLine('早安。'), inputLine('[早安]'), inputLine('时雨：[早安]'),
    inputLine('时雨：*微笑*早安。'), {silent: true}, {origin: undefined}, {speaker: null},
    {text: '### 时间：早安'}, {text: '*笑*早安。*转身*'}] satisfies Partial<Page>[]) {
    assert.equal(speech({...page, actors, ...patch}), undefined)
  }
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
