import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import test, { type TestContext } from 'node:test'
import { checkTypeScript } from './check-typescript.ts'

function fixture(t: TestContext) {
  const root = mkdtempSync(join(tmpdir(), 'nekos-ts-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  function write(name: string, text = '') {
    const file = join(root, name)
    mkdirSync(dirname(file), { recursive: true })
    writeFileSync(file, text)
  }
  const browser = { extends: './base.json', include: ['web/**/*.tsx'] }
  const node = { extends: './base.json', compilerOptions: { erasableSyntaxOnly: true }, include: ['scripts/**/*.ts'] }
  write('base.json', JSON.stringify({ compilerOptions: { strict: true, noLib: true, types: [] } }))
  write('tsconfig.json', JSON.stringify(browser))
  write('tsconfig.node.json', JSON.stringify(node))
  write('web/app.tsx')
  write('scripts/build.ts')
  return { write, node, check: () => checkTypeScript(root) }
}

test('唯一的 JavaScript 例外按完整路径匹配，跳过依赖、产物和实验目录', t => {
  const { write, check } = fixture(t)
  for (const file of ['src/cli/repl/web/frontend/sw.js', 'worklog/demo.js', 'target/web/app.js',
    'dist/output.mjs', 'node_modules/lib/bin.cjs', 'tools/node_modules/sample/index.jsx']) write(file)
  assert.deepEqual(check(), [])
  const invalid = ['web/sw.js', 'tool.mjs', 'scripts/run.cjs', 'ui/view.jsx', 'src/other.JS', 'tools/dist/source.js']
  for (const name of invalid) write(name)
  assert.deepEqual(check(), invalid.map(name => name + ': 请使用 TypeScript').sort())
})

test('检查独立入口和经由导入纳入的文件，报告配置遗漏的全部 TypeScript 源码', t => {
  const { write, check } = fixture(t)
  write('scripts/build.ts', "import '../shared/supported.ts'")
  write('shared/supported.ts', 'export {}')
  assert.deepEqual(check(), [])
  const invalid = ['new/task.ts', 'new/app.tsx', 'new/cli.mts', 'new/server.cts']
  for (const name of invalid) write(name)
  assert.deepEqual(check(), invalid.map(name => name + ': 未纳入 TypeScript 项目').sort())
})

test('检查继承后的严格选项，拒绝单独关闭检查或禁用 Node 类型擦除限制', t => {
  const { write, node, check } = fixture(t)
  write('base.json', JSON.stringify({ compilerOptions: { strict: false } }))
  assert.deepEqual(check(), ['tsconfig.json: 必须启用 strict', 'tsconfig.node.json: 必须启用 strict'])
  write('base.json', JSON.stringify({ compilerOptions: { strict: true } }))
  node.compilerOptions.erasableSyntaxOnly = false
  write('tsconfig.node.json', JSON.stringify(node))
  write('tsconfig.json', JSON.stringify({
    extends: './base.json', compilerOptions: { noCheck: true, strictNullChecks: false }, include: ['web/**/*.tsx']
  }))
  assert.deepEqual(check(), [
    'tsconfig.json: noCheck 会跳过类型检查',
    'tsconfig.json: 不得单独关闭 strictNullChecks',
    'tsconfig.node.json: Node 脚本必须启用 erasableSyntaxOnly'
  ])
})

test('文件级跳过检查会失败，普通字符串不触发', t => {
  const { write, check } = fixture(t)
  write('scripts/build.ts', "const example = '// @ts-nocheck'")
  assert.deepEqual(check(), [])
  write('scripts/build.ts', '#!/usr/bin/env node\n// @ts-nocheck\nexport {}')
  assert.deepEqual(check(), ['scripts/build.ts: @ts-nocheck 会跳过类型检查'])
})
