import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual as equal } from 'node:util'
import { readJson, sameFile, writeJsonAtomic } from '../shared/files.ts'
import {
  isPlainObject,
  requireNonEmptyString as text,
  resolveSafeRelativePath,
} from '../contracts/manifest-boundary.ts'
import type { Defect } from '../contracts/manifest.ts'
import type { RoleOutput } from '../contracts/output.ts'
import type { AgentContext } from '../agent/tasks.ts'
import { standardPath } from '../agent/studio.ts'
import { inspectionGroups } from './inspection.ts'
import { edition, microInputs } from './registration.ts'
import { project } from '../image/matte.ts'
import { parallel } from '../shared/scheduler.ts'
import { pixelsEqual } from '../image/pixels.ts'
import { decodePng, encodePng } from '../image/png.ts'
import type { ActorSpec } from '../contracts/spec.ts'
import { ask } from '../agent/ask.ts'
import { designEvidence, requiresScreens } from './evidence.ts'
import { cellAssignment, readDesignChoices } from './choices.ts'
import { designProof } from './proof.ts'
import type { DesignChoice, DesignBrief, DesignRound, DesignResult } from './types.ts'

function strings(value: unknown) {
  if (!Array.isArray(value)) throw new Error('精修要求或审校条目无效')
  return value.map((s) => text(s, '条目'))
}

function comparison(reply: Record<string, unknown>) {
  if (
    reply.completed !== true ||
    typeof reply.decision !== 'string' ||
    !['improved', 'unchanged', 'regressed', 'neither', 'uncertain'].includes(reply.decision)
  )
    throw new Error('新旧原画择优未完成')
  text(reply.evidence, '择优依据')
  if (!Array.isArray(reply.regressions)) throw new Error('择优缺少回归检查')
  const regressions = reply.regressions.map(designProof)
  if (reply.decision === 'regressed' && !regressions.length) throw new Error('择优退步缺少举证')
  return { improved: reply.decision === 'improved' && !regressions.length, regressions }
}

// Only the production side of another attempt on the same parent needs
// these counterexamples. They are not defects of the retained parent.
export function rejectedRegressions(folders: string[], cell: string, output: RoleOutput) {
  return folders.flatMap((folder) => {
    const file = path.join(folder, cell, 'receipt.json')
    if (!fs.existsSync(file)) return []
    const receipt = readJson(file)
    if (!isPlainObject(receipt)) throw new Error('缺少返修比较回执')
    return comparison(output.decode(receipt.reply)).regressions
  })
}

type Inspector = 'micro_game' | 'micro_inspect' | 'micro_identity' | 'micro_cross'
function assess(reply: Record<string, unknown>, ids: string[], role: Inspector, key: string) {
  const observations = role === 'micro_inspect' ? ['silhouette', 'actorLeft', 'actorRight', 'contact', 'finish'] : []
  if (
    reply.completed !== true ||
    !Array.isArray(reply.findings) ||
    !equal(strings(reply.checked).sort(), [...ids].sort())
  )
    throw new Error('精修审校遗漏、重复或未完成')
  // Observations are an audit trail. Only substantiated findings can
  // become repair requirements, never the coverage notes themselves.
  const inspection = Object.fromEntries(observations.map((k) => [k, text(reply[k], '原画观察 ' + k)]))
  const preferences = strings(reply.preferences).map((summary, i) => ({
    id: role + '_' + key + '_preference_' + i,
    summary,
    domain: role,
    reason: '审美偏好，仅供择优参考',
  }))
  const defects = reply.findings.map((f: unknown, i): Defect => {
    if (
      !isPlainObject(f) ||
      typeof f.cell !== 'string' ||
      !ids.includes(f.cell) ||
      (f.scope !== 'macro' && f.scope !== 'micro')
    )
      throw new Error('精修问题归属无效')
    const id = role + '_' + key + '_' + i
    return {
      id,
      rootCauseId: id,
      title: text(f.title, '问题'),
      domain: role === 'micro_identity' ? '角色一致性' : f.scope === 'macro' ? '构图与表演' : '原画精修',
      trigger: f.cell,
      evidence: [
        { kind: 'note', text: text(f.condition, '触发条件') },
        ...designProof(f).map((note) => ({ kind: 'note' as const, text: note })),
      ],
      acceptance: text(f.acceptance, '验收要求'),
      reproduced: true,
      source: role,
    }
  })
  return { role, key, ...inspection, summary: text(reply.summary, '审校说明'), preferences, defects }
}

function fileCopy(file: string, dest: string) {
  fs.mkdirSync(path.dirname(dest), { recursive: true })
  fs.copyFileSync(file, dest, fs.constants.COPYFILE_EXCL)
  if (!sameFile(file, dest)) throw new Error('精修样本发生变化')
  return dest
}

function standardOf(root: string) {
  const standard = text(fs.readFileSync(path.join(root, 'standard.md'), 'utf8'), '设计标准')
  if (standard !== text(fs.readFileSync(standardPath, 'utf8'), '美术标准'))
    throw new Error('美术标准变化，请重新审校设计稿')
  return standard
}

function checkGoals(spec: ActorSpec, requirements: DesignRound['requirements']) {
  const cells = new Set(spec.cells.map((c) => c.id))
  for (const r of [...requirements.open, ...requirements.preserve]) {
    if (!r.checks.length || r.checks.some((c) => !cells.has(c.trigger)))
      throw new Error('缺少设计验收项或样本绑定无效')
  }
}

// Separate the full source canvas from the game camera. Independent
// reviewers receive the brief but never the planner's notes or repair log.
function subjects(brief: DesignBrief, cell: ActorSpec['cells'][number], choice: DesignChoice) {
  const { spec } = brief
  const originalBrief = {
    name: spec.name,
    identity: spec.identity,
    accessories: spec.accessories,
    expressions: spec.expressions,
    cell: cell.id,
    pose: { label: cell.pose.label, brief: cell.pose.brief },
    outfit: { label: cell.outfit.label, brief: cell.outfit.brief },
    behaviors: cellAssignment(cell, brief.behaviors).requests,
  }
  return { originalBrief, inspection: { ...originalBrief, camera: choice.camera } }
}

function viewsOf(root: string, id: string, kind: 'views' | 'blind') {
  return Array.from({ length: kind === 'views' ? 4 : 2 }, (_, i) => path.join(root, kind, id, i + '.png'))
}

export async function inspectArtwork(input: DesignRound): Promise<DesignResult> {
  const { ctx, brief, dir, out, source: folderRoot } = input
  const { spec, lines, background } = brief
  const decisions = readDesignChoices(folderRoot, brief)
  const standard = standardOf(folderRoot)
  checkGoals(spec, input.requirements)
  const source = (id: string) => path.join(out, 'originals', id + '.png')
  const game = (id: string) => viewsOf(out, id, 'views')
  const inputs = spec.cells.map((cell) => {
    const id = cell.id,
      choice = decisions.get(id)!
    const art = edition(folderRoot, id)
    const original = fileCopy(art.png, source(id))
    const image = decodePng(fs.readFileSync(original))
    const { transform, image: frame } = project(spec, image)
    // Only the game camera uses the registration. Preserve the native
    // drawing for independent art reviews and the eventual handoff.
    let viewSource = original
    if (
      image.width !== frame.width || image.height !== frame.height ||
      transform.width !== image.width || transform.height !== image.height ||
      transform.left !== 0 || transform.top !== 0
    ) {
      viewSource = path.join(out, 'registered', id + '.png')
      fs.mkdirSync(path.dirname(viewSource), { recursive: true })
      fs.writeFileSync(viewSource, encodePng(frame.width, frame.height, frame.rgba), { flag: 'wx' })
    }
    const folder = path.join(dir, 'micro', id)
    fs.mkdirSync(folder, { recursive: true })
    // A composited PNG may not have an editable authoring master.
    // Never lift one from a previous round, or retain a copied stale one.
    if (art.xcf) {
      const prior = input.previous && edition(input.previous, id)
      if (!prior || !prior.xcf || !sameFile(art.xcf, prior.xcf) || sameFile(art.png, prior.png)) {
        fileCopy(art.xcf, path.join(out, 'authors', id + '.xcf'))
      }
    }
    return { id, choice, art, transform, viewSource, folder, ...subjects(brief, cell, choice) }
  })
  const registration: { cell: string; transform: ReturnType<typeof project>['transform']; metrics: unknown }[] = []
  const snapshots: { image: string; game: string[]; blind: string[] }[] = []
  await parallel(
    inputs.map((item, i) => ({ item, i })),
    ctx.config.budget.concurrency,
    async ({ item, i }) => {
      ctx.signal?.throwIfAborted()
      const { id, choice, transform } = item
      const dest = fs.mkdtempSync(path.join(item.folder, 'views-'))
      const image = fileCopy(item.viewSource, path.join(dest, 'input.png'))
      const shots = await input.views({
        png: image,
        background,
        out: dest,
        camera: choice.camera,
        lines,
        signal: ctx.signal,
      })
      if (!sameFile(image, item.viewSource) || !sameFile(item.art.png, source(id)))
        throw new Error('精修取景时原稿变化或配准画面变化')
      if (
        shots.game.length !== 4 ||
        shots.blind.length !== 2 ||
        new Set([...shots.game, ...shots.blind]).size !== 6
      )
        throw new Error('缺少精修实机审片')
      for (const type of ['views', 'blind'] as const) {
        const files = type === 'views' ? shots.game : shots.blind
        viewsOf(out, id, type).forEach((file, j) => fileCopy(files[j], file))
      }
      snapshots[i] = { image, game: shots.game, blind: shots.blind }
      registration[i] = { cell: id, transform, metrics: shots.metrics }
    },
  )
  writeJsonAtomic(path.join(out, 'registration.json'), registration)
  writeJsonAtomic(path.join(out, 'choices.json'), [...decisions.values()])
  fs.writeFileSync(path.join(out, 'standard.md'), standard + '\n')
  const results: ReturnType<typeof assess>[] = []
  const review = async (
    role: Inspector,
    key: string,
    ids: string[],
    vars: Record<string, string>,
    images: string[],
  ) => {
    return ask(ctx, role, path.join(dir, role, key), vars, images, (r) => assess(r, ids, role, key))
  }
  const jobs = inputs.flatMap((item) => {
    const { id, inspection, originalBrief } = item
    const [desktopShort, , mobileShort] = game(id)
    return [
      () =>
        review(
          'micro_game',
          id,
          [id],
          {
            STANDARD: standard,
            BRIEF: JSON.stringify(inspection),
            VIEWS: JSON.stringify({ desktopShort: 1, mobileShort: 2 }),
          },
          [desktopShort, mobileShort],
        ),
      () =>
        review(
          'micro_inspect',
          id,
          [id],
          {
            STANDARD: standard,
            BRIEF: JSON.stringify(originalBrief),
            VIEWS: JSON.stringify({ inspected: 1 }),
          },
          [source(id)],
        ),
      () =>
        review(
          'micro_identity',
          id,
          [id],
          {
            STANDARD: standard,
            BRIEF: JSON.stringify(originalBrief),
            VIEWS: JSON.stringify({ identity: 1, inspected: 2 }),
          },
          [brief.reference, source(id)],
        ),
    ]
  })
  for (const [index, group] of inspectionGroups(spec).entries()) {
    if (group.length < 2) continue
    const ids = group.map((s) => s.id)
    const samples = group.map(({ id, pose, outfit }, i) => ({ id, pose, outfit, attachment: i + 1 }))
    jobs.push(() =>
      review(
        'micro_cross',
        String(index),
        ids,
        { STANDARD: standard, SAMPLES: JSON.stringify({ identity: spec.identity, samples }) },
        ids.map(source),
      ),
    )
  }
  await parallel(
    jobs.map((job, i) => ({ job, i })),
    ctx.config.budget.concurrency,
    async ({ job, i }) => {
      results[i] = await job()
    },
  )
  const defects = results.flatMap((r) => r.defects)

  inputs.forEach(({ id, art, viewSource }, i) => {
    const s = snapshots[i]
    if (
      !sameFile(art.png, source(id)) ||
      !sameFile(viewSource, s.image) ||
      game(id).some((f, j) => !sameFile(f, s.game[j])) ||
      viewsOf(out, id, 'blind').some((f, j) => !sameFile(f, s.blind[j]))
    )
      throw new Error('送审原画或游戏截图变化 ' + id)
  })
  for (const r of results)
    for (const d of r.defects) {
      const [desktop, , mobile] = game(d.trigger)
      const evidence =
        r.role === 'micro_game'
          ? [desktop, mobile]
          : r.role === 'micro_identity'
            ? [brief.reference, source(d.trigger)]
            : [source(d.trigger)]
      d.evidence.push(...evidence.map((f) => ({ kind: 'image' as const, path: f })))
    }
  writeJsonAtomic(path.join(out, 'reviews.json'), results)
  return {
    defects,
    preferences: results.flatMap((r) => r.preferences),
    summary: results.map((r) => r.summary).join('\n'),
  }
}

function comparisonInput(dir: string, brief: DesignBrief) {
  const { spec } = brief
  standardOf(dir)
  const chosen = readDesignChoices(dir, brief)
  const frames = new Map<string, { png: string; choice: DesignChoice }>()
  for (const [id, { png }] of microInputs(dir, spec)) {
    // Verify the complete local record even for original-only comparisons.
    for (const file of viewsOf(dir, id, 'views')) {
      resolveSafeRelativePath(dir, path.relative(dir, file).split(path.sep).join('/'), '返修截图', {
        allowedExtensions: ['.png'],
      })
    }
    frames.set(id, { png, choice: chosen.get(id)! })
  }
  return frames
}

// The incumbent remains authoritative unless every changed cell independently
// improves. Neither a decision nor a raw comparison can close a repair claim.
export async function compareRepair(
  ctx: AgentContext,
  dir: string,
  brief: DesignBrief,
  prior: string,
  candidate: string,
  goals: DesignRound['requirements'],
  first: string,
): Promise<boolean> {
  const { spec } = brief
  checkGoals(spec, goals)
  const baseline = comparisonInput(first, brief)
  const before = first === prior ? baseline : comparisonInput(prior, brief)
  const after = comparisonInput(candidate, brief)
  const standard = standardOf(candidate)
  const jobs = spec.cells.flatMap((cell) => {
    const { id } = cell
    const design = baseline.get(id)!,
      old = before.get(id)!,
      next = after.get(id)!
    const { inspection } = subjects(brief, cell, next.choice)
    if (
      sameFile(old.png, next.png) ||
      pixelsEqual(decodePng(fs.readFileSync(old.png)), decodePng(fs.readFileSync(next.png)))
    )
      return []
    const applies = (r: (typeof goals.open)[number]) => r.checks.some((c) => c.trigger === id)
    const indexed = designEvidence([first, prior, candidate], id, requiresScreens(goals, id))
    const { first: initial, last, current } = indexed
    const vars = {
      STANDARD: standard,
      BRIEF: JSON.stringify({
        ...inspection,
        design: design.choice,
        prior: old.choice,
        candidate: next.choice,
      }),
      GOALS: JSON.stringify({
        open: goals.open.filter(applies),
        preserve: goals.preserve.filter(applies),
        feedback: goals.feedback?.find((x) => x.cell === id)?.goal,
      }),
      VIEWS: JSON.stringify({
        design: initial,
        prior: last,
        candidate: current,
        screens: indexed.screens,
      }),
    }
    return [{ id, vars, indexed }]
  })
  if (!jobs.length || goals.feedback?.some((e) => !jobs.some((j) => j.id === e.cell))) return false
  const outcomes: boolean[] = []
  await parallel(
    jobs.map((job, i) => ({ job, i })),
    ctx.config.budget.concurrency,
    async ({ job, i }) => {
      outcomes[i] = await ask(
        ctx,
        'micro_compare',
        path.join(dir, 'micro_compare', job.id),
        job.vars,
        job.indexed.images,
        (r) => comparison(r).improved,
      )
      job.indexed.verify()
    },
  )
  return outcomes.every(Boolean)
}
