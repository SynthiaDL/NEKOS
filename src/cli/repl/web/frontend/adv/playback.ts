import { prepareStage } from './stage.ts'
import { readStory, type Page } from './story.ts'

const durations = { cut: 0, step: 400, slow: 760, fade: 350 }
const speeds = { slow: 82, normal: 47, fast: 22, instant: 0 }
const segmenter = new Intl.Segmenter('zh', { granularity: 'grapheme' })

export type Speed = keyof typeof speeds
export type Playback = ReturnType<typeof createPlayback>
export type Position = { index: number, page: Page, total: number, boundary: boolean }

type Surface = {
  art: HTMLElement
  words: HTMLElement
  speed(): Speed
  reduced(): boolean
  paused(): boolean
  visible(): boolean
  showText(): void
  onPage(position: Position): void
  onAuto(auto: boolean): void
  onComplete(complete: boolean): void
  onEnd?: () => void
  onEarlier?: () => void
}

// Only page changes and control state cross into Solid. The animation clock owns
// partial glyphs, movement, decoded images and the exact final frame.
export function createPlayback(title: string, pages: Page[], ui: Surface) {
  const ids = new Set(pages.map(p => p.id))
  const { words, art, onEnd, onEarlier } = ui
  let index: number, glyphs: string[], elapsed: number, cursor: number, duration: number
  let paint: (progress: number) => void, complete: boolean | undefined, visibleCount: number
  let frame = 0, last = 0, auto = false, idle = 0, stopped = false
  const preload = new Map<string, HTMLImageElement>()
  const boundary = () => pages[index + 1]?.turn !== pages[index].turn

  function setAuto(value: boolean) {
    auto = value
    idle = 0
    ui.onAuto(auto)
  }

  function wake() {
    cancelAnimationFrame(frame)
    last = performance.now()
    if (!stopped && !ui.paused()) frame = requestAnimationFrame(update)
  }

  function hasUnreadLines() {
    return words.scrollTop + words.clientHeight + 2 < words.scrollHeight
  }

  function draw() {
    const n = Math.min(glyphs.length, Math.floor(cursor))
    if (visibleCount !== n) {
      words.textContent = glyphs.slice(0, n).join('')
      visibleCount = n
    }
    paint(duration ? Math.min(elapsed / duration, 1) : 1)
    const done = n === glyphs.length && elapsed >= duration
    if (complete !== done) {
      complete = done
      ui.onComplete(done)
    }
    if (complete && (boundary() || hasUnreadLines())) setAuto(false)
  }

  function finish() {
    elapsed = duration
    cursor = glyphs.length
    idle = 0
    draw()
  }

  function update(now: number) {
    if (ui.paused() || stopped) return
    const dt = Math.max(0, now - last)
    last = now
    if (!complete) {
      const delay = Math.min(duration, 220)
      const writing = Math.min(dt, Math.max(0, elapsed + dt - delay))
      const ms = speeds[ui.speed()]
      elapsed += dt
      cursor = ms ? cursor + writing / ms : glyphs.length
      draw()
    } else if (auto && !boundary()) {
      if (hasUnreadLines()) {
        setAuto(false)
        return
      }
      idle += dt
      if (idle >= 1400 + 72 * glyphs.length) {
        display(index + 1)
        return
      }
    }
    if (!complete || (auto && !boundary())) frame = requestAnimationFrame(update)
  }

  function display(next: number, settled = false) {
    if (!Number.isInteger(next) || !pages[next] || stopped) return
    index = next
    const page = pages[index]
    const previous = pages[index - 1] ?? page
    ui.showText()
    ui.onPage({ index, page, total: pages.length, boundary: boundary() })
    const text = page.silent ? '……' : page.text
    glyphs = Array.from(segmenter.segment(text), item => item.segment)
    duration = ui.reduced() || !index ? 0 : durations[page.motion]
    cursor = page.silent || ui.speed() === 'instant' ? glyphs.length : 0
    elapsed = idle = 0
    paint = prepareStage(art, previous, page, pages[index + 1], preload)
    visibleCount = -1
    words.scrollTop = 0
    if (settled) finish()
    else draw()
    wake()
  }

  function advance() {
    if (stopped) return
    if (!ui.visible()) { ui.showText(); wake(); return }
    if (!complete) return finish()
    if (hasUnreadLines()) {
      words.scrollTop += words.clientHeight * .85
      return
    }
    if (index + 1 < pages.length) display(index + 1)
    else if (onEnd) onEnd()
    else display(0)
  }

  function goTo(next: number) {
    if (stopped || !Number.isInteger(next) || !pages[next]) return
    setAuto(false)
    display(next, true)
  }
  function back() {
    if (index > 0) goTo(index - 1)
    else onEarlier?.()
  }
  function replay() {
    if (stopped) return
    setAuto(false)
    display(index)
  }

  function destroy() {
    stopped = true
    cancelAnimationFrame(frame)
    preload.clear()
  }

  function append(rows: unknown) {
    if (stopped) return
    const batch = readStory({ title, pages: rows }, document.baseURI)
    const target = pages.length
    if (batch.pages.some(p => ids.has(p.id))) throw new TypeError('新增页重复')
    for (const p of batch.pages) {
      pages.push(p)
      ids.add(p.id)
    }
    setAuto(false)
    display(target)
  }

  function latest() {
    if (stopped) return
    setAuto(false)
    let first = pages.length - 1
    while (first && pages[first - 1].turn === pages[first].turn) first--
    display(first)
  }
  return { advance, back, replay, goTo, latest, append, wake, setAuto, destroy,
    start: (initial: number) => display(initial), current: () => pages[index].id }
}
