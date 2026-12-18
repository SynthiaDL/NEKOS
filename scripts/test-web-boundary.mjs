import test from 'node:test'
import assert from 'node:assert/strict'
import { commandResult, historyPage, snapshot } from '../src/cli/repl/web/frontend/boundary.ts'

test('快照接受未选档和空选项，拒绝异常的取消权限与回合数', () => {
  const empty = {version: 'first', last: {notice: null}, active: null, session: null}
  assert.equal(snapshot(empty).session, null)
  const session = {id: 'book', scene: null, player: '店长', count: 1, time: '09:00', options: null}
  const active = {id: 'job', phase: '处理中', seconds: 2, cancel: false}
  assert.deepEqual(snapshot({...empty, session, active}).session.options, [])
  assert.throws(() => snapshot({...empty, active: {...active, cancel: 'false'}}), TypeError)
  assert.throws(() => snapshot({...empty, session: {...session, count: -1}}), TypeError)
  assert.throws(() => commandResult({accepted: true}), TypeError)
})

test('历史窗口仅接受连续且止于请求位置的回合', () => {
  const row = turn => ({turn, time: '09:00', input: '问候', body: '早安。', backgrounds: null})
  const data = {before: 1, turns: [row(2), row(3)], opening: null, openingBackground: null}
  assert.deepEqual(historyPage(data, 3), data)
  assert.throws(() => historyPage(data, 4), TypeError)
  assert.throws(() => historyPage({...data, turns: [row(2),row(2)]}, 3), TypeError)
  assert.throws(() => historyPage({...data, turns: []}, 1), TypeError)
  assert.deepEqual(historyPage({...data, before: 0, turns: []}, 0).turns, [])
})

test('判景和 Web 对空行、换行、跨段旁白与未闭合方括号使用同一页序', async () => {
  const {readFile} = await import('node:fs/promises')
  const {paragraphs} = await import('../src/cli/repl/web/frontend/adv/paragraphs.ts')
  const cases = JSON.parse(await readFile(new URL('../tests/fixtures/adv-pages.json',import.meta.url),'utf8'))
  for (const [raw, pages] of cases) assert.deepEqual(paragraphs(raw), pages)
})

test('跨历史窗口逐页取图，未知地点清空背景，拒绝路径越界和错位', async () => {
  const {replayPages} = await import('../src/cli/repl/web/frontend/adv/pages.ts')
  const row = {turn:17,time:'09:00',input:'甲：走吧。',body:'[出门。\n\n到达。]\n乙：*回头*走吧。'}
  const history = backgrounds => historyPage({before:16,opening:null,openingBackground:null,turns:[{...row, backgrounds}]},17)
  const frames = ['/adv/shop-day.png', null, '/adv/street-day.png']
  assert.deepEqual(replayPages(history(frames)).map(p => p.background), frames)
  for (const bad of [frames.slice(1), [], 'x', [null,null,'/adv/../secret.png'],
    ['https://example.com/adv/a.png',null,null], [null,3,null]]) assert.throws(() => history(bad), TypeError)
})

test('仅允许按服务器分配的图片身份读取私图，不接受目录、查询串或私有开场图', () => {
  const url = '/api/adv/01941dbc-9c75-7032-929f-e15f2fa42121'
  const page = {before:0,opening:'开场',openingBackground:null,
    turns:[{turn:1,time:'09:00',input:'',body:'抵达。',backgrounds:[url]}]}
  assert.deepEqual(historyPage(page,1),page)
  assert.throws(()=>historyPage({...page,openingBackground:url},1),TypeError)
  for(const invalid of [url+'?x=1',url+'/../../state',url.toUpperCase(),'/api/adv/local-place','/api/adv/']) {
    assert.throws(()=>historyPage({...page,turns:[{...page.turns[0],backgrounds:[invalid]}]},1),TypeError)
  }
})
