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
  const row = turn => ({turn, time: '09:00', input: '问候', body: '早安。'})
  const data = {before: 1, turns: [row(2), row(3)], opening: null, openingBackground: null}
  assert.deepEqual(historyPage(data, 3), data)
  assert.throws(() => historyPage(data, 4), TypeError)
  assert.throws(() => historyPage({...data, turns: [row(2),row(2)]}, 3), TypeError)
  assert.throws(() => historyPage({...data, turns: []}, 1), TypeError)
  assert.deepEqual(historyPage({...data, before: 0, turns: []}, 0).turns, [])
})
