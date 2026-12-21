import { comparisonPage } from '../human/compare.ts'
import { randomInt, randomUUID } from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import { readJson, sameFile, writeJsonAtomic } from '../shared/files.ts'
import { standardPath } from '../agent/studio.ts'
import { isPlainObject, requireNonEmptyString as text, resolveSafeRelativePath } from '../contracts/manifest-boundary.ts'
import { frameDelta, pixelsEqual, resizeRgbaBilinear } from '../image/pixels.ts'
import { crop } from '../image/matte.ts'
import { parallel } from '../shared/scheduler.ts'
import { decodePng, encodePng } from '../image/png.ts'
import type { AgentContext } from '../agent/tasks.ts'
import { ask } from '../agent/ask.ts'
import { readDesignChoices } from './choices.ts'
import type { DesignBrief } from './types.ts'

const votes = ['A', 'B', 'tie', 'uncertain', 'neither']
function decision(v: Record<string, unknown>) {
  if (v.completed !== true || typeof v.choice !== 'string' || !votes.includes(v.choice))
    throw new Error('设计换序比较不完整')
  return {
    choice: v.choice,
    reason: text(v.reason, '综合依据'),
    motion: text(v.motion, '动作依据'),
    style: text(v.style, '画风依据'),
    expression: text(v.expression, '角色表现'),
  }
}
type Decision = ReturnType<typeof decision>

const galleryViews = ['desktopShort', 'desktopLong', 'mobileShort', 'mobileLong', 'original', 'detail']
function pair(dir: string, roots: string[], id: string, order: number, cameraChanged: boolean, checks: (() => void)[]) {
  const sources = roots.map((root) =>
    [0, 1, 2, 3, 4].map(
      (n) =>
        resolveSafeRelativePath(
          root,
          n === 4 ? 'originals/' + id + '.png' : 'views/' + id + '/' + n + '.png',
          '设计对照图',
          { allowedExtensions: ['.png'] },
        ).absolute,
    ),
  )
  let changed = cameraChanged
  let originalChanged = false
  for (let i = 0; i < 5; i++) {
    const [a, b] = sources.map((row) => decodePng(fs.readFileSync(row[i])))
    if (i !== 4 && (a.width !== b.width || a.height !== b.height)) throw new Error('实机对照视口不一致')
    if (!pixelsEqual(a, b)) {
      changed = true
      if (i === 4) originalChanged = true
    }
  }
  if (!changed) {
    checks.push(() => {
      for (const [i, file] of sources[0].entries()) {
        const other = sources[1][i]
        if (
          !sameFile(file, other) &&
          !pixelsEqual(decodePng(fs.readFileSync(file)), decodePng(fs.readFileSync(other)))
        )
          throw new Error('比较期间未变格出现新差异')
      }
    })
    return
  }
  // Keep the gallery portable. Anonymous inputs are snapshots of both
  // approved sets and are rechecked against the source after the votes.
  fs.mkdirSync(dir, { recursive: true })
  const copies = sources.map((row, side) =>
    row.map((src, j) => {
      const dest = path.join(dir, (side === order ? 'A' : 'B') + '-' + j + '.png')
      if (!fs.existsSync(dest)) fs.copyFileSync(src, dest, fs.constants.COPYFILE_EXCL)
      if (!sameFile(src, dest)) throw new Error('已送审图像发生变化')
      return dest
    }),
  )
  const verify = () =>
    sources.forEach((row, side) =>
      row.forEach((file, j) => {
        if (!sameFile(file, copies[side][j])) throw new Error('比较期间原稿或取景发生变化')
      }),
    )
  const [a, b] = copies.map((row) => decodePng(fs.readFileSync(row[4])))
  const w = Math.min(a.width, b.width),
    h = Math.min(a.height, b.height)
  const delta = a.width === b.width && a.height === b.height ? frameDelta(a, b).bounds : null
  // Local changes get a tightly registered detail. When the entire pose
  // changed, use a shared upper-body crop rather than a midpoint at the skirt.
  const local = delta && delta.right - delta.left < 512 && delta.bottom - delta.top < 512
  const x = local ? (delta.left + delta.right) / 2 : w / 2,
    y = local ? (delta.top + delta.bottom) / 2 : h / 3
  const width = Math.min(w, local ? 512 : 832),
    height = Math.min(h, local ? 512 : 640)
  const xywhZoom = [
    Math.max(0, Math.min(w - width, Math.floor(x - width / 2))),
    Math.max(0, Math.min(h - height, Math.floor(y - height / 2))),
    width,
    height,
    2,
  ]
  for (const [side, image] of [a, b].entries()) {
    const detail = crop(image, { left: xywhZoom[0], top: xywhZoom[1], width, height })
    const file = path.join(dir, (side === order ? 'A' : 'B') + '-5.png')
    const bytes = encodePng(
      width * 2,
      height * 2,
      resizeRgbaBilinear(detail, width, height, width * 2, height * 2),
    )
    if (!fs.existsSync(file)) fs.writeFileSync(file, bytes, { flag: 'wx' })
    if (!fs.readFileSync(file).equals(bytes)) throw new Error('设计局部图发生变化')
    copies[side].push(file)
  }
  return { copies, verify, xywhZoom, originalChanged }
}

export async function compareDesign(
  ctx: AgentContext,
  dir: string,
  brief: DesignBrief,
  left: string,
  right: string,
): Promise<{ adopt: boolean; reason: string }> {
  ctx.signal?.throwIfAborted()
  const roots = [left, right],
    choices = roots.map((r) => readDesignChoices(r, brief))
  const STANDARD = text(fs.readFileSync(standardPath, 'utf8'), '美术标准')
  const map = path.join(dir, 'presentation.json')
  if (!fs.existsSync(map)) writeJsonAtomic(map, { ticket: randomUUID(), order: randomInt(2) })
  const presentation = readJson(map)
  if (
    !isPlainObject(presentation) ||
    typeof presentation.ticket !== 'string' ||
    !/^[a-f0-9-]{36}$/.test(presentation.ticket) ||
    (presentation.order !== 0 && presentation.order !== 1)
  )
    throw new Error('匿名选稿映射无效')
  const { order, ticket } = presentation
  const checks: (() => void)[] = []
  const cells = brief.spec.cells.flatMap((cell) => {
    const id = cell.id
    const changedCamera = choices[0].get(id)!.camera !== choices[1].get(id)!.camera
    const frames = pair(path.join(dir, 'images', id), roots, id, order, changedCamera, checks)
    if (!frames) return []
    const BRIEF = JSON.stringify({
      identity: brief.spec.identity,
      accessories: brief.spec.accessories,
      expressions: brief.spec.expressions,
      pose: cell.pose,
      outfit: cell.outfit,
      behaviors: brief.behaviors
        .filter((b) => b.cells.includes(id))
        .map(({ intent, usage }) => ({ intent, usage })),
    })
    return [{ id, label: cell.pose.label + ' · ' + cell.outfit.label, BRIEF, frames, results: [] as Decision[] }]
  })
  await parallel(
    cells.filter((cell) => cell.frames.originalChanged).flatMap((cell) => [0, 1].map((first) => ({ cell, first }))),
    ctx.config.budget.concurrency,
    async ({ cell, first }) => {
      const order = [first, 1 - first]
      const images = order.map((n) => cell.frames.copies[n][4])
      const VIEWS = JSON.stringify({ original: { A: 1, B: 2 } })
      cell.results[first] = await ask(
        ctx,
        'design_choice',
        path.join(dir, 'reviews', cell.id, String(first)),
        { BRIEF: cell.BRIEF, STANDARD, VIEWS },
        images,
        decision,
      )
    },
  )
  ctx.signal?.throwIfAborted()
  for (const verify of checks) verify()
  if (!equal(readJson(map), presentation)) throw new Error('比较期间匿名映射变化')
  if (!equal(choices, roots.map((r) => readDesignChoices(r, brief)))) throw new Error('比较期间选稿清单变化')
  const reports = cells.map(({ id, frames, results }) => {
    frames.verify()
    const adopt =
      results.length === 2 &&
      results.every((v, i) => {
        const candidate = i === 0 ? 'B' : 'A'
        return v.choice === candidate
      })
    return { id, adopt, results, comparison: frames.originalChanged ? 'original' : 'view_only', xywhZoom: frames.xywhZoom }
  })
  const adopt = reports.length > 0 && reports.every((v) => v.adopt)
  const reason = !reports.length
    ? '同一画面，保留现用稿'
    : reports
        .map(
          (r) => r.comparison === 'view_only'
            ? r.id + ' 原画相同，无法通过原画区分取景，留待人工选择'
            : r.id + ' ' + (r.adopt ? '两次均支持候选' : '未稳定胜出') + ' · ' +
              r.results.map((d) => d.reason).join(' / '),
        )
        .join('\n')
  writeJsonAtomic(path.join(dir, 'decision.json'), {
    ticket,
    adopt,
    reason,
    reports,
    displayA: order === 0 ? 'left' : 'right',
  })
  const gallery = cells.map((c) => ({
    id: c.id,
    label: c.label,
    images: galleryViews.map((_, i) =>
      [order, 1 - order].map((k) => path.relative(dir, c.frames.copies[k][i]).split(path.sep).join('/')),
    ),
  }))
  fs.writeFileSync(path.join(dir, 'compare.html'), comparisonPage(ticket, gallery))
  return { adopt, reason }
}
