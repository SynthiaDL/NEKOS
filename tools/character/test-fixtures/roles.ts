import fs from 'node:fs'
import path from 'node:path'
import { ALL_PIPELINE_ROLES, promptFields, type RoleName } from '../config.ts'

export const drawingObservations = {
  silhouette: 'private stance',
  actorLeft: 'private left hand',
  actorRight: 'private right hand',
  contact: 'private contact',
  finish: 'private finish',
}

// Offline roles use independent, fully closed examples. Sharing one schema
// between the three reviewers also exercises per-file compilation.
const object = (properties: Record<string, unknown>) => ({
  type: 'object', additionalProperties: false, required: Object.keys(properties), properties,
})
const array = (items: object) => ({ type: 'array', items })
const string = { type: 'string' }
const nullable = { type: ['string', 'null'] }
const integer = { type: 'integer' }
const completed = { type: 'boolean' }
const strings = array(string)
const proof = { evidence: string, requirement: string, exclusion: string }
const issue = { title: string, acceptance: string, ...proof }
const review = {
  completed, checked: strings, preferences: strings, summary: string,
  findings: array(object({ ...issue, condition: string, cell: string, scope: string })),
}
const shared = object(review)
const schemas: Record<RoleName, object> = {
  design_producer: object({ submission: nullable, summary: string }),
  macro_plan: object({ plans: array(object({
    direction: string, camera: string,
    staging: object({ actorLeft: string, actorRight: string, balance: string, contact: string, readability: string }),
  })) }),
  macro_read: object({ completed, action: string, staging: string, mobile: string }),
  macro_pick: object({
    completed, summary: string, preserve: strings, defects: array(object({ ...issue, trigger: string })),
  }),
  micro_game: shared,
  micro_cross: shared,
  micro_identity: shared,
  micro_inspect: object({
    ...review, silhouette: string, actorLeft: string, actorRight: string, contact: string, finish: string,
  }),
  micro_compare: object({ completed, decision: string, evidence: string, regressions: array(object(proof)) }),
  design_group: object({ clusters: array(object({ members: array(integer), reason: nullable })) }),
  design_history: object({
    completed, summary: string,
    findings: array(object({ current: string, previous: nullable, origin: string, evidence: string })),
    omissions: array(object({ previous: string, status: string, evidence: string })),
  }),
  design_choice: object({ completed, choice: string, motion: string, style: string, expression: string, reason: string }),
  production_plan: object({
    completed,
    jobs: array(object({
      cell: string, roots: strings, goal: string, scope: { type: 'string', enum: ['local', 'whole'] },
      regions: array(object({ left: integer, top: integer, width: integer, height: integer })),
    })),
  }),
}

export function roleFixture(dir: string) {
  const configPath = path.join(dir, 'fixture.json')
  const roles = Object.fromEntries(
    ALL_PIPELINE_ROLES.map((name) => {
      const promptFile = name + '.txt'
      const schemaFile = (schemas[name] === shared ? 'review' : name) + '.json'
      fs.writeFileSync(path.join(dir, schemaFile), JSON.stringify(schemas[name]))
      fs.writeFileSync(
        path.join(dir, promptFile),
        [name, ...promptFields[name].map((key) => key + '={{' + key + '}}')].join('\n'),
      )
      return [
        name,
        {
          mode: 'agent',
          backend: 'codex',
          sandbox: 'read-only',
          model: 'offline',
          effort: 'medium',
          promptFile,
          schemaFile,
          imageGeneration: name === 'design_producer',
          allowSystemSkills: false,
          timeoutSec: 5,
        },
      ] as const
    }),
  )
  const raw = {
    schemaVersion: 5,
    studio: { timeoutSec: 120 },
    budget: { maxTotalModelCalls: 60, concurrency: 4 },
    roles,
  }
  fs.writeFileSync(configPath, JSON.stringify(raw))
  return { configPath, raw }
}
