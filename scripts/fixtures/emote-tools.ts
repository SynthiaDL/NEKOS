import assert from 'node:assert/strict'
import { existsSync, readFileSync, renameSync as rename, truncateSync, writeFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'

export * from 'node:fs'
export { integrity } from '../emote-driver.ts'

export function renameSync(from: string, to: string) {
  if (basename(from).startsWith('emote-install-') && existsSync(join(dirname(to), 'fail-publication'))) {
    throw Error('fixture publication failed')
  }
  rename(from, to)
}

export function prepareDriver(text: string) {
  assert.equal(text, 'driver fixture')
  return 'adapted fixture'
}

// Model an EMS port on files staged by the importer, including an output
// larger than the accepted limit without requiring a large source fixture.
export function execFileSync(tool: string, args: string[], options: {cwd: string, timeout: number}) {
  assert.equal(basename(tool), 'PsBuild.exe')
  assert.deepEqual(args, ['port', '-p', 'ems', 'test.psb', 'test-b.psb'])
  assert(options.timeout > 0)
  for (const name of args.slice(3)) {
    const source = readFileSync(join(options.cwd, name))
    const dest = join(options.cwd, basename(name, '.psb') + '.ems.psb')
    if (source.toString('ascii', 0, 4) !== 'raw:') throw Error('fixture port failed')
    writeFileSync(dest, source.subarray(4), {flag: 'wx'})
    if (source.equals(Buffer.from('raw:oversize'))) truncateSync(dest, 96 * 1024 * 1024 + 1)
  }
}
