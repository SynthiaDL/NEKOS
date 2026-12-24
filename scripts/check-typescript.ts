import { readdirSync, readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import ts from 'typescript'

const worker = 'src/cli/repl/web/frontend/sw.js'
const localDirs = new Set(['target', 'dist', 'worklog', 'raw_transcripts', '.nekos'])
const strictOptions = [
  'alwaysStrict', 'noImplicitAny', 'noImplicitThis', 'strictBindCallApply',
  'strictBuiltinIteratorReturn', 'strictFunctionTypes', 'strictNullChecks',
  'strictPropertyInitialization', 'useUnknownInCatchVariables'
] as const satisfies readonly (keyof ts.CompilerOptions)[]

// Walk the working tree independently of tsconfig so new, untracked scripts
// and files outside existing include patterns are checked too.
function* sources(root: string, dir = ''): Generator<string> {
  for (const entry of readdirSync(join(root, dir), { withFileTypes: true })) {
    const path = dir ? dir + '/' + entry.name : entry.name
    if (entry.isDirectory()) {
      if (entry.name === '.git' || entry.name === 'node_modules' || localDirs.has(path)) continue
      yield* sources(root, path)
    } else if (/\.(?:[cm]?[jt]s|[jt]sx)$/i.test(entry.name)) {
      yield path
    }
  }
}

function config(root: string, name: string, issues: string[]) {
  const diagnostic = (d: ts.Diagnostic) => issues.push(name + ': ' + ts.flattenDiagnosticMessageText(d.messageText, '\n'))
  const parsed = ts.getParsedCommandLineOfConfigFile(join(root, name), undefined, {
    ...ts.sys, onUnRecoverableConfigFileDiagnostic: diagnostic
  })
  if (!parsed) return
  parsed.errors.forEach(diagnostic)
  const { options } = parsed
  if (!options.strict) issues.push(name + ': 必须启用 strict')
  if (options.noCheck) issues.push(name + ': noCheck 会跳过类型检查')
  for (const key of strictOptions) {
    if (options[key] === false) issues.push(name + ': 不得单独关闭 ' + key)
  }
  if (name === 'tsconfig.node.json' && !options.erasableSyntaxOnly)
    issues.push(name + ': Node 脚本必须启用 erasableSyntaxOnly')
  return parsed
}

export function checkTypeScript(root: string): string[] {
  const issues: string[] = []
  const pending = new Map<string, string>()
  for (const path of sources(root)) {
    if (/\.(?:[cm]?js|jsx)$/i.test(path)) {
      if (path !== worker) issues.push(path + ': 请使用 TypeScript')
      continue
    }
    const file = resolve(root, path)
    pending.set(file, path)
    const text = readFileSync(file, 'utf8')
    for (const comment of ts.getLeadingCommentRanges(text, 0) ?? []) {
      if (/^\/\/+\s*@ts-nocheck\b/i.test(text.slice(comment.pos, comment.end))) {
        issues.push(path + ': @ts-nocheck 会跳过类型检查')
      }
    }
  }
  const projects = []
  for (const name of ['tsconfig.json', 'tsconfig.node.json']) {
    const project = config(root, name, issues)
    if (!project) continue
    for (const rootFile of project.fileNames) pending.delete(resolve(rootFile))
    projects.push(project)
  }
  // An import can bring a source into a project even outside its root files.
  for (const project of projects) {
    if (!pending.size) break
    const program = ts.createProgram(project.fileNames, project.options)
    for (const file of pending.keys()) if (program.getSourceFile(file)) pending.delete(file)
  }
  for (const path of pending.values()) issues.push(path + ': 未纳入 TypeScript 项目')
  return issues.sort()
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const issues = checkTypeScript(fileURLToPath(new URL('../', import.meta.url)))
  if (issues.length) {
    console.error(issues.join('\n'))
    process.exitCode = 1
  }
}
