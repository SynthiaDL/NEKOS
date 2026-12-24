import fs from 'node:fs'
import path from 'node:path'
import { parseArgs } from 'node:util'
import { pathToFileURL } from 'node:url'
import { loadPreview } from './design/brief.ts'
import { renderViews } from './design/adv.ts'
import { preparePreview } from './design/preview.ts'

// Standalone previews run locally and cannot publish approval.
export async function previewForeground(file: string, out: string, views = renderViews, signal?: AbortSignal) {
  signal?.throwIfAborted()
  const { frame, camera, image, background, lines } = loadPreview(file)
  fs.mkdirSync(path.dirname(out), { recursive: true })
  fs.mkdirSync(out)
  const save = await preparePreview({ frame, png: image, camera, background, lines, views }, signal)
  const { transform } = save(out, 'actor')
  return { out, transform }
}

async function main() {
  const { values } = parseArgs({ options: {
    spec: { type: 'string' }, out: { type: 'string' }, help: { type: 'boolean' },
  } })
  if (values.help || !values.spec || !values.out) {
    console.log('node tools/character/preview-foreground.ts --spec FILE --out NEW_DIR\n' +
      '本机校验透明 PNG、配准并生成黑白底及实机预览。无需模型调用。')
    if (!values.help) process.exitCode = 2
    return
  }
  const controller = new AbortController()
  const cancel = () => controller.abort()
  process.once('SIGINT', cancel)
  try {
    const result = await previewForeground(path.resolve(values.spec), path.resolve(values.out), renderViews, controller.signal)
    console.log(JSON.stringify(result, null, 2))
  } finally {
    process.removeListener('SIGINT', cancel)
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch(error => {
    console.error(error instanceof Error ? error.message : error)
    process.exitCode = 2
  })
}
