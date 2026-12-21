import { Ajv, type ErrorObject, type ValidateFunction } from 'ajv'
import { isDeepStrictEqual } from 'node:util'
import { readJson } from '../shared/files.ts'
import { isPlainObject, type ResolvedPath } from './manifest-boundary.ts'

type Reply = Record<string, unknown>
export interface RoleOutput {
  readSchema(): unknown
  decode(reply: unknown): Reply
}

// Ajv validates the schema language. Our output protocol also requires a
// closed, fully specified object at every level, including array elements.
function checkShape(schema: unknown, field: string) {
  if (!isPlainObject(schema) || !schema.type) throw new Error(field + ' 必须明确字段类型')
  const types = Array.isArray(schema.type) ? schema.type : [schema.type]
  if (types.includes('object')) {
    const { properties, required } = schema
    if (!isPlainObject(properties) || schema.additionalProperties !== false || 'patternProperties' in schema)
      throw new Error(field + ' 必须声明对象字段并禁止额外字段')
    const keys = Object.keys(properties)
    if (!keys.length || !Array.isArray(required) || required.length !== keys.length ||
        keys.some((key) => !required.includes(key)))
      throw new Error(field + ' 所有对象字段都必须在 required 中声明')
    for (const key of keys) checkShape(properties[key], field + '.' + key)
  }
  if (types.includes('array')) checkShape(schema.items, field + '.items')
}

function describe(error: ErrorObject) {
  const at = error.instancePath || '/'
  if (error.keyword === 'required') return at + ' 缺少字段 ' + error.params.missingProperty
  if (error.keyword === 'additionalProperties') return at + ' 多余字段 ' + error.params.additionalProperty
  if (error.keyword === 'type') return at + ' 要求类型 ' + error.params.type
  return at + ' ' + error.message
}

// A configuration owns one compiler and one validator per referenced file.
// Role specs and persisted request identities remain plain JSON.
export function outputCompiler() {
  const ajv = new Ajv({
    strict: true, ownProperties: true,
    coerceTypes: false, useDefaults: false, removeAdditional: false,
  })
  const byFile = new Map<string, ValidateFunction<Reply>>()
  return (role: string, file: ResolvedPath): RoleOutput => {
    const label = 'roles.' + role + '.schemaFile ' + file.relative
    let check = byFile.get(file.absolute)
    if (!check) {
      try {
        const schema = readJson(file.absolute)
        if (!isPlainObject(schema) || schema.type !== 'object' || schema.nullable === true || schema.$async)
          throw new Error('必须声明同步对象输出')
        checkShape(schema, 'output')
        check = ajv.compile<Reply>(schema)
        byFile.set(file.absolute, check)
      } catch (cause) {
        throw new TypeError(label + ' 无效，' + String(cause), { cause })
      }
    }
    const validate = check
    return {
      readSchema() {
        // The subprocess receives a path. Never reuse an earlier validator
        // with a different contract under the same file name.
        const current = readJson(file.absolute)
        if (!isDeepStrictEqual(current, validate.schema)) throw new Error(label + ' 输出协议已变化')
        return current
      },
      decode(reply) {
        if (validate(reply)) return reply
        const error = validate.errors?.[0]
        throw new TypeError('岗位 ' + role + ' 输出协议字段不符 ' + (error ? describe(error) : file.relative))
      },
    }
  }
}
