const el = (id) => document.getElementById(id),
  img = el('art'),
  cell = el('cell'),
  goal = el('goal'),
  draw = el('draw'),
  msg = el('msg')
const drafts = data.sets.map(() => data.cells.map((c) => ({ cell: c.id, goal: '', allowed: [] })))
let selected = data.sets.findIndex((s) => s.id === data.recommended),
  mode = 0,
  drawing = false,
  start = null
const label = (i) => '方案 ' + (i + 1)
el('title').textContent = data.name + ' · 原画定稿'
if (data.outcome) {
  const o = data.outcome
  el('result').hidden = false
  el('result').textContent =
    label(data.sets.findIndex((s) => s.id === o.from)) +
    ' 的上轮修改要求　' +
    o.edits.map((e) => data.cells.find((c) => c.id === e.cell).label + ' · ' + e.goal).join(' / ') +
    '\n' +
    o.results
      .map((v) => (v.eligible ? '返修稿已通过，可切换方案对照。' : '返修稿未采纳 · ' + v.reason))
      .join('\n')
}
for (const [i, c] of data.cells.entries()) cell.add(new Option(i + 1 + ' · ' + c.label, c.id))
const current = () => drafts[selected][cell.selectedIndex]
const pending = () => drafts[selected].filter((x) => x.goal.trim() || x.allowed.length)
function tabs(id, values, onchange) {
  for (const [i, value] of values.entries()) {
    const b = document.createElement('button')
    b.textContent = value
    b.onclick = () => {
      onchange(i)
      render()
    }
    el(id).append(b)
  }
}
tabs(
  'sets',
  data.sets.map(
    (s, i) =>
      label(i) +
      (s.id === data.recommended ? ' · 推荐' : '') +
      (data.outcome?.results.some((r) => r.id === s.id) ? ' · 返修稿' : ''),
  ),
  (i) => {
    selected = i
    drawing = false
  },
)
tabs('modes', ['桌面短句', '桌面长句', '手机短句', '手机长句', '完整原画'], (i) => {
  mode = i
  drawing = false
})
function boxes(extra) {
  const layer = el('boxes')
  layer.replaceChildren()
  if (mode !== 4 || !img.naturalWidth) return
  for (const r of [...current().allowed, ...(extra ? [extra] : [])]) {
    const box = document.createElement('span')
    for (const k of ['left', 'top', 'width', 'height'])
      box.style[k] =
        (100 * r[k]) / (['left', 'width'].includes(k) ? img.naturalWidth : img.naturalHeight) + '%'
    layer.append(box)
  }
}
function update() {
  msg.textContent = ''
  el('agree').checked = false
  const n = current().allowed.length,
    edits = pending(),
    whole = edits.filter((e) => !e.allowed.length).length
  el('scope').textContent = n ? '本格限定 ' + n + ' 个区域' : '未框选 · 提交修改将授权本格整张原画'
  for (const [i, b] of [...el('sets').children].entries())
    b.classList.toggle(
      'draft',
      drafts[i].some((e) => e.goal.trim() || e.allowed.length),
    )
  el('save').textContent = edits.length ? '导出一轮返修要求' : '导出定稿回执'
  el('consent').textContent = edits.length
    ? '确认修改 ' + edits.length + ' 格' + (whole ? '，其中 ' + whole + ' 格允许整图修改' : '，仅限框选区域')
    : '确认采用' + label(selected) + '的全部 ' + data.cells.length + ' 格'
  for (const [i, opt] of [...cell.options].entries())
    opt.textContent =
      i + 1 + ' · ' + data.cells[i].label + (edits.includes(drafts[selected][i]) ? ' · 待改' : '')
  boxes()
}
function render() {
  start = null
  const s = data.sets[selected],
    c = data.cells[cell.selectedIndex]
  el('selection').textContent = label(selected) + '　' + c.label
  el('position').textContent =
    '第 ' + (cell.selectedIndex + 1) + ' / ' + data.cells.length + ' 格　·　' + label(selected)
  for (const [id, value] of [
    ['sets', selected],
    ['modes', mode],
  ])
    [...el(id).children].forEach((b, i) => b.setAttribute('aria-pressed', String(i === value)))
  const original = s.base + '/originals/' + c.id + '.png'
  const url = mode === 4 ? original : s.base + '/views/' + c.id + '/' + mode + '.png'
  if (img.getAttribute('src') !== url) img.src = url
  img.alt = label(selected) + ' · ' + c.label
  el('full').href = original
  goal.value = current().goal
  draw.setAttribute('aria-pressed', String(drawing))
  draw.textContent = drawing ? '完成框选' : '在原画框选'
  img.classList.toggle('draw', drawing)
  update()
}
cell.onchange = () => {
  drawing = false
  render()
}
goal.oninput = () => {
  current().goal = goal.value
  update()
}
draw.onclick = () => {
  mode = 4
  drawing = !drawing
  render()
  if (drawing) el('surface').scrollIntoView({ block: 'nearest' })
}
el('undo').onclick = () => {
  current().allowed.pop()
  update()
}
function point(e) {
  const r = img.getBoundingClientRect(),
    coord = (v, size) => Math.max(0, Math.min(size, Math.round(v * size)))
  return [
    coord((e.clientX - r.left) / r.width, img.naturalWidth),
    coord((e.clientY - r.top) / r.height, img.naturalHeight),
  ]
}
function rect(e) {
  const [x, y] = point(e),
    [a, b] = start.xy
  return { left: Math.min(a, x), top: Math.min(b, y), width: Math.abs(a - x), height: Math.abs(b - y) }
}
img.onpointerdown = (e) => {
  if (!drawing || !img.complete || !img.naturalWidth || !e.isPrimary || e.button !== 0) return
  img.setPointerCapture(e.pointerId)
  start = { id: e.pointerId, xy: point(e) }
}
img.onpointermove = (e) => {
  if (start?.id === e.pointerId) boxes(rect(e))
}
img.onpointercancel = () => {
  start = null
  boxes()
}
img.onpointerup = (e) => {
  if (start?.id !== e.pointerId) return
  const r = rect(e)
  start = null
  if (r.width && r.height) current().allowed.push(r)
  update()
}
function decision() {
  const edits = pending().map((e) => ({ ...e, goal: e.goal.trim() }))
  if (start) throw Error('请先完成框选')
  if (!img.complete || !img.naturalWidth) throw Error('请等待画面加载完成')
  if (edits.some((e) => !e.goal)) throw Error('请为每个框选的画面填写修改要求')
  if (edits.length > data.maxJobs) throw Error('本轮最多可修改 ' + data.maxJobs + ' 格')
  if (!el('agree').checked) throw Error('请先勾选确认范围')
  return {
    ticket: data.ticket,
    candidate: data.sets[selected].id,
    action: edits.length ? 'repair' : 'approve',
    edits,
  }
}
el('save').onclick = () => {
  try {
    const value = decision()
    const url = URL.createObjectURL(new Blob([JSON.stringify(value, null, 2)], { type: 'application/json' }))
    const a = document.createElement('a')
    a.download = 'design-' + data.ticket + '.json'
    a.href = url
    a.click()
    setTimeout(() => URL.revokeObjectURL(url), 5000)
    msg.textContent = '已请求下载。请将下载的 JSON 文件交给管线续跑。'
  } catch (e) {
    msg.textContent = e.message
  }
}
img.onload = () => {
  boxes()
  document.body.dataset.ready = 'yes'
}
img.onerror = () => {
  msg.textContent = '无法加载图片，请检查任务文件是否完整。'
}
render()
