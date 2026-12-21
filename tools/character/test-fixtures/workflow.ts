import fs from 'node:fs'
import path from 'node:path'
import os from 'node:os'
import assert from 'node:assert/strict'
import type { TestContext } from 'node:test'
import { drawingObservations, roleFixture } from './roles.ts'
import { makeRectPng } from './png.ts'
import { writeJsonAtomic } from '../shared/files.ts'
import { runArtPipeline, type ArtOptions } from '../pipeline/run.ts'

export function setup(t: TestContext, initialDefect?: 'macro' | 'micro' | 'mixed') {
  const base = fs.mkdtempSync(path.join(os.tmpdir(), 'art-actor-'))
  t.after(() => fs.rmSync(base, { force: true, recursive: true }))
  const actorDir = path.join(base, 'production')
  const { configPath } = roleFixture(base)
  const drawing = (red: number) => makeRectPng(80, 120, [15, 10, 64, 110], [red, 155, 186, 255]).buf
  fs.writeFileSync(path.join(base, 'a.png'), drawing(60))
  fs.writeFileSync(path.join(base, 'b.png'), drawing(75))
  const matrix = {
    actorId: 'proof',
    name: 'Proof',
    identity: 'identity',
    primary: 'stand_blue',
    canvas: { width: 80, height: 120 },
    margin: 3,
    background: [233, 233, 233],
    outfits: [{ id: 'blue', label: 'blue', brief: 'shirt' }],
    poses: [{ id: 'stand', label: 'stand', brief: 'neutral', coverage: { blue: 'required' } }],
    optional: [],
    expressions: ['smile'],
    accessories: [],
  }
  const designSpecPath = path.join(base, 'request.json')
  const request = {
    matrix,
    reference: 'a.png',
    background: 'b.png',
    lines: ['short', 'a longer line'],
    candidateCount: 1,
    behaviors: [
      {
        id: 'coffee',
        usage: 'event',
        intent: 'secret intent',
        cells: ['stand_blue'],
        cameras: ['thigh'],
        candidates: [{ png: 'a.png', camera: 'thigh' }],
      },
    ],
    repairs: { design: 0, exploration: 0 },
    maxJobs: 2,
    explorations: [{ cell: 'stand_blue', goal: 'soften cuffs', allowed: [] }],
  }
  writeJsonAtomic(designSpecPath, request)
  const log: string[] = []
  let fail = initialDefect
  const defects = [1, 2].map((n) => ({
    title: 'fault ' + n,
    condition: 'view ' + n,
    evidence: 'defect',
    requirement: 'specified ' + n,
    exclusion: 'obstruction visible from both angles ' + n,
    acceptance: 'condition ' + n,
    cell: 'stand_blue',
    scope: 'micro',
  }))
  const ok = (o: unknown) => ({ response: JSON.stringify(o) })
  const deps: NonNullable<ArtOptions['deps']> = {
    async views({ png, out }) {
      const files = Array.from({ length: 6 }, (_, i) => {
        const file = path.join(out, i + '.png')
        fs.copyFileSync(png, file)
        return file
      })
      return { blind: files.slice(0, 2), game: files.slice(2), metrics: {} }
    },
    async roleRunner({ roleName: r, prompt, logDir, attachImages, cwd }) {
      log.push(r)
      if (r === 'macro_read') {
        assert(!prompt?.includes('secret intent'))
        return ok({ completed: true, action: 'coffee', staging: 'ok', mobile: 'ok' })
      }
      if (r === 'macro_pick') {
        const refuse = fail === 'macro'
        return ok({
          completed: true,
          summary: 'private macro decision',
          preserve: refuse ? [] : ['macro-preserve-only-31ac'],
          defects: refuse
            ? defects.map(({ title, condition: trigger, acceptance, evidence, requirement, exclusion }) => ({
                title,
                trigger,
                acceptance,
                evidence,
                requirement,
                exclusion,
              }))
            : [],
        })
      }
      if (r === 'design_group') return ok({ clusters: [{ members: [1, 2], reason: 'one cause' }] })
      if (r === 'micro_identity' || r === 'micro_inspect' || r === 'micro_game') {
        assert.match(prompt!, /secret intent/)
        assert.doesNotMatch(
          prompt!,
          /private macro decision|macro-preserve-only-31ac|condition [12]|private paint|private comparison|refine/,
        )
        assert.equal(attachImages!.length, r === 'micro_inspect' ? 1 : 2)
        assert.equal(fs.readdirSync(cwd).length, attachImages!.length)
        if (r === 'micro_identity')
          return ok({
            summary: 'identity',
            completed: true,
            checked: ['stand_blue'],
            findings: [],
            preferences: [],
          })
        if (r === 'micro_game')
          return ok({
            summary: 'private taste',
            checked: ['stand_blue'],
            completed: true,
            preferences: ['prefer shorter tail'],
            findings: [],
          })
        return ok({
          ...drawingObservations,
          summary: 'private full review',
          checked: ['stand_blue'],
          completed: true,
          preferences: [],
          findings:
            fail === 'micro' ? defects : fail === 'mixed' ? [{ ...defects[0], scope: 'macro' }, defects[1]] : [],
        })
      }
      if (r === 'production_plan') {
        assert.doesNotMatch(prompt!, /private taste|private paint|private full review|private left hand/)
        const roots = initialDefect ? ['D1'] : []
        return ok({
          completed: true,
          jobs: [{ cell: 'stand_blue', roots, goal: 'fix', scope: 'whole', regions: [] }],
        })
      }
      if (r === 'design_choice') {
        assert.equal(attachImages!.length, 2)
        assert.doesNotMatch(prompt!, /private taste|private paint|private full review|soften cuffs/)
        return ok({
          completed: true,
          choice: 'tie',
          motion: 'both',
          style: 'both',
          expression: 'both',
          reason: 'same',
        })
      }
      if (r === 'design_producer') {
        assert.doesNotMatch(prompt!, /prefer shorter tail|private taste/)
        if (initialDefect) {
          assert.match(prompt!, /condition 1/)
          assert.match(prompt!, /condition 2/)
          assert.match(prompt!, /specified 2/)
          assert.match(prompt!, /obstruction visible from both angles 1/)
        }
        const id = 'b'.repeat(32)
        fs.mkdirSync(path.join(logDir, id))
        fs.writeFileSync(path.join(logDir, id, 'candidate.png'), drawing(221))
        fs.writeFileSync(path.join(logDir, id, 'master.xcf'), 'gimp xcf fixture')
        return ok({ submission: id, summary: 'private paint' })
      }
      if (r === 'micro_compare')
        return ok({ completed: true, decision: 'improved', regressions: [], evidence: 'private comparison' })
      if (r === 'design_history') {
        assert.equal(attachImages!.length, 2)
        assert.match(prompt!, /"first":1,"last":1,"current":2/)
        return ok({
          completed: true,
          summary: 'ok',
          findings: [],
          omissions: [{ previous: 'R1', status: 'resolved', evidence: 'both checked' }],
        })
      }
      throw Error('未预期岗位 ' + r)
    },
  }
  const options: ArtOptions = { actorDir, designSpecPath, configPath, quiet: true, deps }
  return {
    options,
    clearDefects() {
      fail = undefined
    },
    log,
    request,
    actorDir,
    base,
    designSpecPath,
    read: (file: string) => JSON.parse(fs.readFileSync(path.join(actorDir, file), 'utf8')),
  }
}
export function receipt(
  options: ArtOptions,
  action: 'approve' | 'repair' = 'approve',
  candidate?: string,
  edits: unknown[] = [],
) {
  const { review } = JSON.parse(fs.readFileSync(path.join(options.actorDir, 'art-state.json'), 'utf8'))
  const file = path.join(options.actorDir, 'opinion-' + review.ticket + '.json')
  writeJsonAtomic(file, { ticket: review.ticket, candidate: candidate ?? review.recommended, action, edits })
  return file
}
export async function approve(options: ArtOptions) {
  const result = await runArtPipeline(options)
  assert('status' in result && result.status === 'awaiting_review' && result.review)
  assert.equal(result.designPath, undefined)
  assert.equal(result.deliveryPath, undefined)
  return runArtPipeline({ ...options, resume: true, feedbackPath: receipt(options) })
}
