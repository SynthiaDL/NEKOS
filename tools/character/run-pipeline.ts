import { runArtPipeline } from './pipeline/run.ts'
import type { Limits } from './design/brief.ts'
import { parseArgs } from 'node:util'
import { pathToFileURL } from 'node:url'

function countOption(value: string | undefined, field: string) {
  if (value === undefined) return undefined
  if (!/^\d+$/.test(value) || !Number.isSafeInteger(Number(value))) throw new TypeError(field + ' 必须是非负安全整数')
  return Number(value)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { values } = parseArgs({
    options: {
      'actor-dir': { type: 'string' },
      'design-spec': { type: 'string' },
      'design-feedback': { type: 'string' },
      'design-repairs': { type: 'string' },
      explorations: { type: 'string' },
      'max-calls': { type: 'string' },
      concurrency: { type: 'string' },
      config: { type: 'string' },
      resume: { type: 'boolean', default: false },
      quiet: { type: 'boolean', default: false },
      'dry-run': { type: 'boolean', default: false },
      help: { type: 'boolean' },
    },
  })
  if (values.help || !values['actor-dir']) {
    console.log(
      [
        '用法: node tools/character/run-pipeline.ts --actor-dir <dir> [选项]',
        '角色原画设计。--design-spec <json> 从委托启动，--resume 读取设计断点。',
        '定稿交付后 --resume 仅校验原交付。如需修改，请在新目录新建任务。',
        '  --design-feedback <json>   与 --resume 一起导入人工定稿页导出的批准或返修回执',
        '  --design-repairs / --explorations <n>   分别配置缺陷返修和审美探索次数',
        '制作原画需要 NEKOS_GIMP_CONSOLE 和 NEKOS_GIMP_MCP_PYTHON。人工定稿后输出 deliveryPath。',
        '选项:',
        '  --concurrency <n>         并发岗位上限，取值 1–8',
        '  --max-calls <n>           编排全程岗位总上限，含返修和复核',
        '  --config <json>           独立岗位配置文件（默认 tools/character/pipeline-config.json）',
        '  --quiet                   关闭 stderr 实时进度日志（stdout 始终仅输出最终 JSON）',
        '  --dry-run                 预演计划，续跑时列出可回收的工作副本，不调用模型也不写任务目录',
      ].join('\n'),
    )
    process.exit(values.help ? 0 : 2)
  }

  const interrupt = new AbortController()
  process.once('SIGINT', () => interrupt.abort(new Error('用户取消')))
  const repairs: Partial<Limits> = {}
  for (const [kind, key] of [['design', 'design-repairs'], ['exploration', 'explorations']] as const) {
    const n = countOption(values[key], key)
    if (n !== undefined) repairs[kind] = n
  }
  const result = await runArtPipeline({
    actorDir: values['actor-dir'],
    designSpecPath: values['design-spec'],
    feedbackPath: values['design-feedback'],
    configPath: values.config,
    maxCalls: countOption(values['max-calls'], 'max-calls'),
    concurrency: countOption(values.concurrency, 'concurrency'),
    signal: interrupt.signal,
    repairs,
    resume: values.resume,
    quiet: values.quiet,
    dryRun: values['dry-run'],
  })
  console.log(JSON.stringify(result, null, 2))
  process.exit('status' in result && !['ready', 'awaiting_review'].includes(result.status) ? 1 : 0)
}
