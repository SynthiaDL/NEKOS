import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import { microInputs } from '../design/registration.ts'
import type { Plan } from '../design/revision.ts'
import { copyTreeContents, files, sameFile } from '../shared/files.ts'
import type { Portfolio } from './batches.ts'
import type { Flow } from './flow.ts'

// Publish the approved set once. A completed task only verifies the existing package.
export function deliverDesign(flow: Flow, evidence: Portfolio, plan: Plan) {
  const decision = flow.review?.decision
  if (decision?.action !== 'approve') throw new Error('缺少人工定稿凭据')
  const selected = evidence.versions.get(decision.candidate)?.at(-1)
  if (!selected?.report.passed || decision.candidate !== evidence.approved)
    throw new Error('未绑定通过的完整设计稿')
  const designPath = selected.out
  const parent = path.join(flow.root, 'delivery')
  const deliveryPath = path.join(parent, decision.ticket)
  if (flow.status === 'ready' && (flow.designPath !== designPath || flow.deliveryPath !== deliveryPath))
    throw new Error('定稿与交付目录不匹配')

  const frames = microInputs(designPath, plan.brief.spec)
  const manifest = {
    approval: decision,
    attempts: flow.batches.map((b) => ({ name: b.name, folder: b.folder })),
    matrix: plan.raw,
    lines: plan.brief.lines,
    cells: plan.brief.spec.cells.map(({ id }) => ({
      id,
      original: 'originals/' + id + '.png',
      ...(frames.get(id)!.xcf ? { master: 'authors/' + id + '.xcf' } : {}),
    })),
    acceptance: {
      round: selected.report.round,
      result: selected.report.result,
      confirmedDefects: selected.report.dedupedDefects.length,
    },
  }
  const record = Buffer.from(JSON.stringify(manifest, null, 2) + '\n')
  const source = files(designPath)
  const expected = [...source, 'design.json'].sort()
  function verify(dir: string) {
    if (!equal(files(dir), expected) || !fs.readFileSync(path.join(dir, 'design.json')).equals(record) ||
        !source.every((f) => sameFile(path.join(designPath, f), path.join(dir, f))))
      throw new Error('定稿交付包已变化')
  }
  // Publish by renaming a complete sibling. If the checkpoint replace was
  // interrupted after publication, only a byte-identical package is reusable.
  if (flow.status !== 'ready') fs.mkdirSync(parent, { recursive: true })
  if (!fs.lstatSync(parent, { throwIfNoEntry: false })?.isDirectory()) throw new Error('定稿交付目录无效')
  if (!fs.existsSync(deliveryPath)) {
    if (flow.status === 'ready') throw new Error('定稿交付包缺失')
    const stage = fs.mkdtempSync(path.join(parent, '.preparing-'))
    copyTreeContents(designPath, stage)
    fs.writeFileSync(path.join(stage, 'design.json'), record, { flag: 'wx' })
    // Verify the payload and manifest together, once before publication.
    if (!equal(files(designPath), source)) throw new Error('定稿交付来源已变化')
    verify(stage)
    fs.renameSync(stage, deliveryPath)
  }
  verify(deliveryPath)
  return { designPath, deliveryPath }
}
