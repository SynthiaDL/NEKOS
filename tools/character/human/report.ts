import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { observationChecks, type Preference, type MergedDefect } from '../contracts/manifest.ts'
import type { GateReport } from '../review/verdict.ts'

function escapeHtml(s: unknown) {
  return String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')
}
function toRelLink(p: string, evidenceBaseDir: string, outputDir: string) {
  const absOut = path.resolve(outputDir)
  const abs = path.resolve(evidenceBaseDir, p)
  const rel = path.relative(absOut, abs)
  if (path.isAbsolute(rel)) return pathToFileURL(abs).href
  return rel.split(path.sep).map(encodeURIComponent).join('/')
}

const changeLabels = [
  ['added', '首次记录'],
  ['unresolved', '未修复'],
  ['resolved', '复查确认已修复'],
  ['regressed', '回归'],
  ['unverified', '待复查'],
] as const

function attemptLabel(report: GateReport) {
  const { repairs, maxRepairs, explored, maxExplorations } = report.budget
  return `第 ${report.round} 轮 · 返修 ${repairs}/${maxRepairs} 次 · 探索 ${explored}/${maxExplorations} 次`
}

export function renderReviewReportHtml(report: GateReport, outputDir: string) {
  const relLink = (p: string) => toRelLink(p, report.evidenceBaseDir, outputDir)

  const domains = new Map<string, MergedDefect[]>()
  for (const d of report.dedupedDefects) {
    if (!domains.has(d.domain)) domains.set(d.domain, [])
    domains.get(d.domain)!.push(d)
  }

  const navLinks = [...domains.entries()]
    .map(([dom, items], i) => `<a href="#dom-${i}">${escapeHtml(dom)} · ${items.length}</a>`)
    .join('')

  let serial = 0
  const sectionsHtml = [...domains.entries()]
    .map(([dom, items], i) => {
      const articles = items
        .map((d) => {
          serial++
          const idx = String(serial).padStart(2, '0')
          const checks = observationChecks(d)
          const rows = checks
            .map(
              (o) =>
                `<li><code>${escapeHtml(o.id)}</code> · ${escapeHtml(o.source)} · ${escapeHtml(o.title)}<p>${escapeHtml(o.trigger)}</p><p>验收　${escapeHtml(o.acceptance)}</p>${o.technicalBoundary ? `<p>边界　${escapeHtml(o.technicalBoundary)}</p>` : ''}</li>`,
            )
            .join('')
          const figs = d.evidence
            .filter((e) => e.kind === 'image')
            .map((e) => {
              if (e.kind !== 'image') return ''
              const rel = relLink(e.path)
              return `<figure><a href="${escapeHtml(rel)}"><img loading="lazy" src="${escapeHtml(rel)}" alt="${escapeHtml(e.caption || d.title)}"></a><figcaption>${escapeHtml(e.caption || rel)}</figcaption></figure>`
            })
            .join('')
          const notes = d.evidence
            .filter((e) => e.kind !== 'image')
            .map((e) => {
              if (e.kind === 'file') {
                const rel = relLink(e.path)
                return `<li><a href="${escapeHtml(rel)}">${escapeHtml(e.caption || rel)}</a></li>`
              }
              return `<li>${escapeHtml(e.text)}</li>`
            })
            .join('')
          return `
        <article id="item-${idx}">
          <b>${idx}　缺陷</b>
          <div>
            <h3>${escapeHtml(d.title)}</h3>
            <p><strong>触发路径：</strong>${escapeHtml(d.trigger)}</p>
            <p><strong>修复验收：</strong>${escapeHtml(d.acceptance)}</p>
            <p class="meta">根因归并：<code>${escapeHtml(d.rootCauseId)}</code> · 来源：${escapeHtml(d.sources.join(', '))}</p>
            ${checks.length > 1 ? `<details><summary>逐条验收 · ${checks.length} 条观察</summary><ol>${rows}</ol></details>` : ''}
            ${notes ? `<ul class="ev-notes">${notes}</ul>` : ''}
            ${figs ? `<details open><summary>证据图 · ${d.evidence.filter((e) => e.kind === 'image').length} 张</summary><div class="grid">${figs}</div></details>` : ''}
          </div>
        </article>`
        })
        .join('')
      return `<section id="dom-${i}"><div><h2>${escapeHtml(dom)}</h2><a href="#top">回到顶部 ↑</a></div>${articles}</section>`
    })
    .join('')

  const statusText = report.passed
    ? 'PASS · 确证缺陷已清零，放行'
    : report.action === 'escalate_to_human'
      ? 'FAIL · 返修次数已用完，交人类裁决'
      : 'FAIL · 退回生产岗返修'
  const notesHtml = (title: string, notes: Preference[]) =>
    notes.length
      ? `<section><h2>${title}</h2><ul>${notes.map((n) => `<li><strong>${escapeHtml(n.domain)}</strong> ${escapeHtml(n.summary)}（${escapeHtml(n.reason)}）</li>`).join('')}</ul></section>`
      : ''
  const changeRows = changeLabels
    .map(([key, label]) => {
      const roots = report.changes[key]
      return `<li><strong>${label} ${roots.length}</strong> ${roots.map((id) => `<code>${escapeHtml(id)}</code>`).join(' · ')}</li>`
    })
    .join('')

  const assessment = report.assessment
  // Only count validated mappings. A prose summary can miscount after regrouping.
  const restored = assessment?.omissions.filter((o) => o.status === 'still_present').length ?? 0
  const describe = (id: string, title?: string) =>
    escapeHtml(title ?? report.dedupedDefects.find((d) => d.rootCauseId === id)?.title ?? id)
  const attribution = assessment
    ? `<section id="assessment"><div><h2>跨轮复核</h2><a href="#top">回到顶部 ↑</a></div>
    <p>独立审校记录 ${assessment.findings.length} 条问题。复核补回漏报 ${restored} 项，确认已修复 ${assessment.omissions.length - restored} 项。归并后共有 ${report.counts.defects} 个待处理根因。</p><ul>${assessment.findings
      .map((f) => {
        const origin =
          f.origin === 'same'
            ? '同一根因'
            : f.origin === 'previously_visible'
              ? '上轮已可见'
              : f.origin === 'new'
                ? '本轮出现'
                : '来源未定'
        return `<li><strong>${origin}</strong> · ${describe(String(f.previous ?? f.current), f.title)}<p>${escapeHtml(f.evidence)}</p><details><summary>核对标识</summary><code>${escapeHtml(f.current)}</code>${f.previous ? ' → <code>' + escapeHtml(f.previous) + '</code>' : ''}</details></li>`
      })
      .join(
        '',
      )}${assessment.omissions.map((o) => `<li><strong>${o.status === 'resolved' ? '确认已修复' : '本轮漏报，仍存在'}</strong> · ${describe(o.previous, o.title)}<p>${escapeHtml(o.evidence)}</p></li>`).join('')}</ul></section>`
    : ''
  const boundariesHtml =
    report.technicalBoundaries.length > 0
      ? `<section id="boundaries"><div><h2>已登记技术边界与工艺取舍</h2><a href="#top">回到顶部 ↑</a></div><ul>${report.technicalBoundaries.map((b) => `<li>${escapeHtml(b)}</li>`).join('')}</ul></section>`
      : ''

  return `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>${escapeHtml(report.actorName)} · ${escapeHtml(report.gate)} 独立审校报告</title>
<style>
  *{box-sizing:border-box}
  body{margin:0;color:#252c34;background:#f7f6f2;font:16px/1.7 "Microsoft YaHei","PingFang SC",system-ui,sans-serif}
  header,main{width:min(1120px,92%);margin:auto;overflow-wrap:anywhere}
  header{padding-top:36px}
  h1,small{text-wrap:balance}
  h1{font-size:clamp(26px,3.8vw,42px);line-height:1.28;margin:8px 0 12px}
  h2{font-size:clamp(20px,2.8vw,28px);margin:0}
  h3{font-size:18px;margin:0 0 6px}
  a{color:#09635f;text-underline-offset:4px}
  .verdict{padding:14px 18px;border-radius:8px;margin:16px 0;font-weight:700}
  .verdict.pass{background:#e3f1ed;border-left:4px solid #1e6c5e;color:#154a40}
  .verdict.fail{background:#faeae6;border-left:4px solid #ac3422;color:#7f2214}
  .counts{display:flex;flex-wrap:wrap;gap:12px;margin:12px 0;font-size:15px}
  .counts span{background:#fff;border:1px solid #d5d8d7;border-radius:999px;padding:3px 12px}
  nav{display:flex;gap:6px 20px;flex-wrap:wrap;border-block:1px solid #c6cac9;padding:12px 0;margin-top:16px}
  nav a{font-weight:700;text-decoration:none}
  section{margin-top:36px}
  section>div{display:flex;justify-content:space-between;align-items:baseline;padding-bottom:10px;border-bottom:2px solid #343c43}
  article{display:grid;grid-template-columns:88px 1fr;gap:14px;padding:18px 0;border-bottom:1px solid #d5d8d7}
  article p{margin:4px 0;color:#3f4852}
  .meta{font-size:13.5px;color:#626b75}
  b{font-size:14px;color:#4c6172;white-space:nowrap}
  #assessment ul{padding:0;list-style:none}
  #assessment li{padding:14px 0;border-bottom:1px solid #d5d8d7}
  #assessment li strong{color:#09635f}
  #assessment p{margin:6px 0;color:#3f4852}
  #assessment details{font-size:14px;color:#545f69}
  summary{cursor:pointer}
  section>div>a{flex:none}
  article b{color:#ac3422}
  .grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(280px,100%),1fr));gap:16px;margin-top:10px}
  figure{margin:0}
  figure img{width:100%;max-height:400px;object-fit:contain;background:#edece7;border:1px solid #dddcd5;border-radius:4px;display:block}
  figcaption{font-size:13.5px;color:#59606b;margin-top:4px}
  main{padding-bottom:56px}
  @media(max-width:680px){article{grid-template-columns:1fr;gap:4px}}
</style>
</head>
<body id="top">
<header>
  <small>NEKOS · ${attemptLabel(report)}</small>
  <h1>${escapeHtml(report.actorName)} · ${escapeHtml(report.gate)} 审校报告</h1>
  <div class="verdict ${report.passed ? 'pass' : 'fail'}">门禁裁决：${escapeHtml(statusText)}</div>
  <div class="counts">
    <span>确证缺陷 ${report.counts.defects}</span>
    <span>主观偏好 ${report.counts.preferences}</span>
    <span>审校提交 ${report.totalRawDefects - restored}${restored ? ' · 复核补回 ' + restored : ''} · 归并后 ${report.dedupedDefects.length}</span>
    ${assessment ? '<span><a href="#assessment">查看跨轮复核 ↓</a></span>' : ''}
  </div>
  ${navLinks ? `<nav>${navLinks}</nav>` : ''}
</header>
<main>
  ${sectionsHtml || '<section><p>本轮所有检查项均未发现已复现缺陷。</p></section>'}
  <section><h2>根因变化</h2><ul>${changeRows}</ul></section>
  ${attribution}
  ${notesHtml('本轮主观偏好', report.preferences)}
  ${boundariesHtml}
</main>
</body>
</html>
`
}

export function renderEscalation(report: GateReport) {
  const heading = `# ${report.actorName} · ${report.gate} 超限升级人工裁决摘要`
  if (report.action !== 'escalate_to_human') throw new Error('仅超限时生成升级摘要')
  const statusLine = 'FAIL · 达到返修上限'
  const lines = [
    heading,
    '',
    `**${statusLine}** · ${attemptLabel(report)} · 确证缺陷 ${report.counts.defects} 项`,
    '',
    ...(report.dedupedDefects.length
      ? [
          '## 未修复的缺陷',
          '',
          ...report.dedupedDefects.flatMap((d) => [
            `- **${d.title}**（${d.domain}）`,
            ...observationChecks(d).map(
              (o) => `  - ${o.id} · ${o.title} · ${o.trigger}。验收要求为${o.acceptance}`,
            ),
          ]),
          '',
        ]
      : []),
    '## 根因变化',
    '',
    ...changeLabels.map(
      ([key, label]) => `- ${label} ${report.changes[key].length} 项 ${report.changes[key].join('、')}`,
    ),
    '',
    '## 主观偏好与技术边界',
    '',
    ...report.preferences.map((n) => `- **${n.summary}**（${n.domain}） ${n.reason}`),
    ...(report.technicalBoundaries.length > 0
      ? report.technicalBoundaries.map((b) => `- **技术边界**：${b}`)
      : ['- 无额外登记的技术边界。']),
    '',
  ]
  return lines.join('\n')
}
