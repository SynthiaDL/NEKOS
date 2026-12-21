import { renderReviewReportHtml, renderEscalation } from '../human/report.ts'
import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import {
  evaluateGate,
  gateBudget,
  observationChecks,
  validateDefect,
  type Defect,
  type GateInput,
  type MergedDefect,
} from '../contracts/manifest.ts'
import {
  isPlainObject,
  requireNonEmptyString,
  requirePositiveInt,
  validatePreferences,
} from '../contracts/manifest-boundary.ts'
import { readAssessment } from './reconcile.ts'
import { writeJsonAtomic, readJson } from '../shared/files.ts'
import { decodePng } from '../image/png.ts'

interface PriorReview {
  gate: string
  round: number
  history: { seen: string[]; open: string[]; visual: string[] }
}
interface ReportOptions extends GateInput {
  actorName: string
  previous: PriorReview | undefined
  evidenceBaseDir: string
  assessment?: ReturnType<typeof readAssessment>
}
export type GateReport = ReturnType<typeof buildGateVerdict>

function checkEvidenceFile(absPath: string, image: boolean) {
  try {
    const st = fs.lstatSync(absPath)
    if (!st.isFile() || (image && st.size <= 0)) return false
    if (image && path.extname(absPath).toLowerCase() === '.png') decodePng(fs.readFileSync(absPath))
    return true
  } catch {
    return false
  }
}

function verifyEvidenceLinks(defects: Defect[], baseDir: string) {
  const broken = []
  for (const d of defects) {
    for (const ev of d.evidence) {
      if (ev.kind === 'note') continue
      if (!checkEvidenceFile(path.resolve(baseDir, ev.path), ev.kind === 'image')) broken.push(d.id + ':' + ev.path)
    }
  }
  return broken
}

// Keep unresolved roots through a preflight short circuit. A skipped review
// cannot establish that an earlier finding disappeared.
function compareRounds(
  gate: string,
  round: number,
  defects: MergedDefect[],
  previous: PriorReview | undefined,
  coverage: GateInput['coverage'],
) {
  if (previous ? previous.gate !== gate || previous.round !== round - 1 : round !== 1)
    throw new Error('前轮裁决与当前阶段或轮次不匹配')
  const seen = new Set(previous?.history.seen)
  const open = new Set(previous?.history.open)
  const visual = new Set(previous?.history.visual)
  const now = new Set(defects.map((d) => d.rootCauseId))
  const changes: {
    added: string[]
    unresolved: string[]
    resolved: string[]
    regressed: string[]
    unverified: string[]
  } = {
    added: [],
    unresolved: [],
    resolved: [],
    regressed: [],
    unverified: [],
  }
  for (const root of now) {
    if (open.has(root)) changes.unresolved.push(root)
    else if (seen.has(root)) changes.regressed.push(root)
    else changes.added.push(root)
    seen.add(root)
  }
  for (const root of open) {
    if (now.has(root)) continue
    if (coverage === 'full' || !visual.has(root)) changes.resolved.push(root)
    else changes.unverified.push(root)
  }
  const pendingVisual = coverage === 'full' ? [...now] : [...visual]
  return {
    changes,
    history: { seen: [...seen], open: [...now, ...changes.unverified], visual: pendingVisual },
  }
}

function reportFor(input: ReportOptions) {
  const actorName = requireNonEmptyString(input.actorName, 'actorName')
  const evidenceBaseDir = path.resolve(requireNonEmptyString(input.evidenceBaseDir, 'evidenceBaseDir'))
  const verdict = evaluateGate(input)
  const { gate, round, dedupedDefects, coverage } = verdict
  const delta = compareRounds(gate, round, dedupedDefects, input.previous, coverage)
  const boundaries = dedupedDefects.flatMap((d) =>
    d.observations.flatMap((o) => o.technicalBoundary ? [o.technicalBoundary] : []),
  )
  return {
    actorName,
    evidenceBaseDir,
    ...verdict,
    ...delta,
    ...(input.assessment ? { assessment: input.assessment } : {}),
    technicalBoundaries: [...new Set(boundaries)],
  }
}

export function buildGateVerdict(input: ReportOptions) {
  const report = reportFor(input)
  const brokenLinks = verifyEvidenceLinks(report.dedupedDefects, report.evidenceBaseDir)
  if (brokenLinks.length > 0)
    throw new Error(`审校报告存在失效证据链接 (${brokenLinks.length} 处): ${brokenLinks.join(', ')}`)
  return report
}

// The batch owner compares the entire evidence tree with its sealed copy.
// Rebuild derived fields from the observations and the exact preceding verdict.
export function readGateReport(file: string, previous: GateReport | undefined): GateReport {
  const raw = readJson(file)
  if (
    !isPlainObject(raw) ||
    (raw.coverage !== 'full' && raw.coverage !== 'preflight') ||
    !Array.isArray(raw.dedupedDefects) ||
    !Array.isArray(raw.unreproducedDropped)
  )
    throw new Error('设计裁决记录无效')
  const report = reportFor({
    actorName: requireNonEmptyString(raw.actorName, 'actorName'),
    gate: requireNonEmptyString(raw.gate, 'gate'),
    round: requirePositiveInt(raw.round, 'round'),
    previous,
    budget: gateBudget(raw.budget),
    coverage: raw.coverage,
    preferences: validatePreferences(raw.preferences),
    defects: [
      ...raw.dedupedDefects.flatMap((d: unknown) => observationChecks(d)),
      ...raw.unreproducedDropped.map((d: unknown) => validateDefect(d)),
    ],
    evidenceBaseDir: requireNonEmptyString(raw.evidenceBaseDir, 'evidenceBaseDir'),
    assessment: raw.assessment === undefined ? undefined : readAssessment(raw.assessment),
  })
  if (!isDeepStrictEqual(raw, report)) throw new Error('设计裁决与观察或验收历史不符')
  return report
}

export function writeVerdictFiles(verdictDir: string, report: GateReport) {
  fs.mkdirSync(verdictDir, { recursive: true })
  const verdictPath = path.join(verdictDir, 'verdict.json')
  const htmlPath = path.join(verdictDir, 'review-report.html')
  const escPath = path.join(verdictDir, 'escalation-summary.md')
  fs.rmSync(escPath, { force: true })
  writeJsonAtomic(verdictPath, report)
  fs.writeFileSync(htmlPath, renderReviewReportHtml(report, verdictDir), 'utf8')
  if (report.action === 'escalate_to_human') {
    fs.writeFileSync(escPath, renderEscalation(report), 'utf8')
  }
  return { verdictPath, htmlPath, escPath }
}
