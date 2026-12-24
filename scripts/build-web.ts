import { build } from 'vite'
import solid from '@solidjs/vite-plugin'
import { mkdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { checkPortraitCatalog } from './adv-portraits.ts'
import portraits from '../assets/la-soleil/characters/v1-internal/manifest.json' with { type: 'json' }

checkPortraitCatalog(portraits)
const web = fileURLToPath(new URL('../src/cli/repl/web/frontend/', import.meta.url))
type Entry = { input: string; main: string; chunks: string[]; root?: string }
const entries = new Map<unknown, Entry>([
  [false, { input: 'app.tsx', main: 'app.js', chunks: ['adv/replay.js'] }],
  [true, { input: 'adv/index.ts', main: 'index.js', chunks: [] }],
  ['gallery', { input: 'preview/index.tsx', main: 'index.js', chunks: [] }],
  ['art-board', { root: fileURLToPath(new URL('../tools/character/board/', import.meta.url)), input: 'index.tsx', main: 'index.js', chunks: [] }]
])

// Keep HTTP routes explicit. Reject unexpected chunks instead of publishing a directory.
export async function bundle(preview: unknown, { dev = false } = {}) {
  const entry = entries.get(preview)
  if (!entry) throw Error('Unknown browser entry')
  const root = entry.root ?? web
  const notices = 'licenses.md'
  const result = await build({
    configFile: false, envFile: false, publicDir: false, logLevel: 'error',
    root, plugins: [solid({ dev })],
    build: {
      // Preserve light-dark(): scheme selection follows the player's setting,
      // which may differ from the operating system's prefers-color-scheme.
      target: 'es2022', cssTarget: 'esnext', write: false, modulePreload: false,
      // Keep styles for dynamic imports in the same stylesheet as the entry.
      cssCodeSplit: false, assetsInlineLimit: 0, license: { fileName: notices },
      rolldownOptions: {
        input: join(root, entry.input),
        output: { entryFileNames: entry.main, chunkFileNames: 'adv/[name].js', assetFileNames: 'ui[extname]' }
      }
    }
  })
  if (!('output' in result)) throw Error('Expected one Web bundle')
  const { output } = result
  const assets = new Map<string, string>()
  for (const file of output) {
    const source = file.type === 'chunk' ? file.code : file.source
    if (typeof source !== 'string') throw Error('Unexpected binary asset: ' + file.fileName)
    assets.set(file.fileName, source)
  }
  const names = [entry.main, ...entry.chunks, 'ui.css', notices]
  if (output.length !== names.length || names.some(name => !assets.get(name))) {
    throw Error('Unexpected browser assets: ' + output.map(file => file.fileName).join(', '))
  }
  // Bundle the notices for all included libraries without publishing another route.
  const license = assets.get(notices)!.replaceAll('*/', '* /')
  assets.delete(notices)
  assets.set(entry.main, '/*!\n' + license + '*/\n' + assets.get(entry.main))
  return assets
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { values, positionals } = parseArgs({ options: { dev: { type: 'boolean' } }, allowPositionals: true })
  if (positionals.length > 1) throw Error('Expected at most one web output directory')
  const out = positionals[0] ?? 'target/web'
  const assets = await bundle(false, { dev: values.dev })
  await mkdir(join(out, 'adv'), { recursive: true })
  for (const [name, content] of assets) await writeFile(join(out, name), content)
}
