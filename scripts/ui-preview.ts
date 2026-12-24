// Local-only component gallery. The frame shares the page's origin, not its viewport.
import { listenLocal, localAddress, type PreviewAsset } from './preview-server.ts'
import { readFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { pathToFileURL } from 'node:url'
import { bundle } from './build-web.ts'

export async function uiPreview() {
  const files = new URL('../src/cli/repl/web/frontend/', import.meta.url)
  const output = await bundle('gallery', {dev: true})
  const page = await readFile(new URL('preview/index.html', files))
  const assets = new Map<string, PreviewAsset>([
    ['/', ['text/html', page]],
    ['/sample', ['text/html', page]],
    ['/index.js', ['text/javascript', output.get('index.js')!]],
    ['/ui.css', ['text/css', output.get('ui.css')!]],
    ['/app.css', ['text/css', await readFile(new URL('app.css', files))]],
    ['/adv/adv.css', ['text/css', await readFile(new URL('adv/adv.css', files))]],
  ])
  const server = createServer((req, res) => {
    if (req.method !== 'GET' || !req.url || req.headers.host !== '127.0.0.1:' + localAddress(server).port)
      return res.writeHead(404).end()
    if (req.url === '/favicon.ico') return res.writeHead(204).end()
    const asset = assets.get(req.url)
    if (!asset) return res.writeHead(404).end()
    const frames = req.url === '/' ? "frame-ancestors 'none'; frame-src 'self'" : "frame-ancestors 'self'"
    res.writeHead(200, {
      'Content-Type': asset[0] + '; charset=utf-8',
      'Cache-Control': 'no-store',
      'X-Content-Type-Options': 'nosniff',
      'Content-Security-Policy': "default-src 'none'; script-src 'self'; style-src 'self'; base-uri 'none'; form-action 'none'; " + frames,
    })
    res.end(asset[1])
  })
  return { server, url: await listenLocal(server) }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const {url} = await uiPreview()
  console.log('NEKOS 组件预览  ' + url + '  (Ctrl+C 退出)')
}
