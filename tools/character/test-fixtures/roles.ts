import fs from 'node:fs'
import path from 'node:path'
import { readAgentSpec, type AgentName } from '../config.ts'
import { outputCompiler } from '../contracts/output.ts'

export function roleFixture(dir: string, name: AgentName) {
  const raw = {
    mode: 'agent',
    backend: 'codex',
    sandbox: 'read-only',
    model: 'offline',
    effort: 'medium',
    imageGeneration: name === 'board_generate',
    allowSystemSkills: false,
    timeoutSec: 5,
    promptFile: name + '.txt',
    schemaFile: name + '.json',
  }
  const schema = {
    type: 'object',
    additionalProperties: false,
    required: ['submission', 'summary'],
    properties: {
      submission: { type: ['string', 'null'] },
      summary: { type: 'string' },
    },
  }
  fs.writeFileSync(path.join(dir, raw.promptFile), 'example {{TASK}}')
  fs.writeFileSync(path.join(dir, raw.schemaFile), JSON.stringify(schema))
  const load = (input: unknown = raw) => readAgentSpec(name, input, dir, ['TASK'], outputCompiler())
  return { raw, load }
}
