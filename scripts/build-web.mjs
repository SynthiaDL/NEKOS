import { build } from 'vite'
import solid from 'vite-plugin-solid'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { checkPortraitCatalog } from './adv-portraits.mjs'
import portraits from '../assets/la-soleil/characters/v1-internal/manifest.json' with { type: 'json' }

checkPortraitCatalog(portraits)
const web = fileURLToPath(new URL('../src/cli/repl/web/frontend/', import.meta.url))

// Keep HTTP routes explicit. Reject unexpected chunks instead of publishing a directory.
export async function bundle(preview) {
  const names = preview ? ['index.js'] : ['app.js', 'adv/replay.js']
  const { output } = await build({
    configFile: false, envFile: false, publicDir: false, logLevel: 'error',
    root: web, plugins: [solid()],
    build: {
      target: 'es2022', write: false, modulePreload: false,
      rollupOptions: {
        input: join(web, preview ? 'adv/index.ts' : 'app.tsx'),
        output: { entryFileNames: names[0], chunkFileNames: 'adv/[name].js' }
      }
    }
  })
  const chunks = new Map(output.map(file => [file.fileName, file.code]))
  if (chunks.size !== names.length || names.some(name => !chunks.get(name))) {
    throw Error('Unexpected browser assets: ' + [...chunks.keys()].join(', '))
  }
  const license = await readFile(new URL('../node_modules/solid-js/LICENSE', import.meta.url), 'utf8')
  chunks.set(names[0], '/*! SolidJS\n' + license + '*/\n' + chunks.get(names[0]))
  return chunks
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const out = process.argv[2] ?? 'target/web'
  const chunks = await bundle(false)
  await mkdir(join(out, 'adv'), { recursive: true })
  for (const [name, code] of chunks) await writeFile(join(out, name), code)
}
