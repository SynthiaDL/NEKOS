import { pageText } from './line.ts'
import { mouthAt, pageSpeech } from './speech.ts'
import { prepareIdle, prepareStage, releaseImages, syncBackgrounds as syncStageBackgrounds, type StageImages } from './stage.ts'
import type { BackgroundState } from '../boundary.ts'
import type { IdleSession, IdleStage } from './idle.ts'
import { readStory, type Page } from './story.ts'

const durations = { cut: 0, step: 400, slow: 760, fade: 350 }
const speeds = { slow: 82, normal: 47, fast: 22, instant: 0 }
const segmenter = new Intl.Segmenter('zh', { granularity: 'grapheme' })

export type Speed = keyof typeof speeds
export type Playback = ReturnType<typeof createPlayback>
export type Position = { index: number, page: Page, total: number, boundary: boolean }

export function pageCue(position: Position, end: '本回合结束' | '完' | '请稍候') {
  if (position.index === position.total - 1) return end
  return position.boundary ? '下一回合' : '下一页'
}

export type Bookmark = {
  id: string
  furthest: string
  scroll: number
  cursor: number
  elapsed: number
  complete: boolean
}

type Surface = {
  imagePool?: StageImages['pool']
  idleSession?: IdleSession
  art: HTMLElement
  words: HTMLElement
  speed(): Speed
  reduced(): boolean
  paused(): boolean
  idlePaused?: () => boolean
  visible(): boolean
  showText(): void
  onPage(position: Position): void
  onAuto(auto: boolean): void
  onComplete(complete: boolean): void
  onOverflow(more: boolean): void
  canEnd?: () => boolean
  onEnd?: () => void
  onEarlier?: () => void
}

type DisplayMode = 'play' | 'restart' | 'settle' | 'restore'

// The typewriter, mouth and expressions use the same table of UTF-16 ends, so a
// reaction can never split a grapheme. The validated phrase is unique in the
// spoken suffix, but may also occur in the preceding action.
function prepareLine(page: Page, animation: IdleStage | undefined, mode: DisplayMode) {
  const text = pageText(page)
  const restore = mode !== 'play'
  let voice = animation && (mode === 'play' || mode === 'restart') ? pageSpeech(page, text) : undefined
  let spoken: number | undefined
  function silence() {
    if (spoken !== undefined) animation?.silence()
    spoken = undefined
    voice = undefined
  }
  const ends = [0]
  for (const item of segmenter.segment(text)) ends.push(item.index + item.segment.length)
  const actors = page.actors.map(({id, expression}) => {
    const after = expression?.after
    const end = after ? text.lastIndexOf(after.phrase) + after.phrase.length : undefined
    return {id, initial: expression?.initial ?? null, after, end}
  })
  return {
    length: ends.length - 1,
    slice: (from: number, to = ends.length - 1) => text.slice(ends[from], ends[to]),
    reveal(before: number, through: number) {
      if (!animation) return
      if (voice && spoken === undefined && ends[through] > voice.offset) spoken = 0
      for (const {id, initial, after, end} of actors) {
        if (after && end !== undefined && ends[through] >= end) {
          if (before < 0 || ends[before] < end) animation.expression(id, after.target, before < 0 && restore)
        } else if (before < 0) animation.expression(id, initial, restore)
      }
    },
    silence,
    get speaking() { return spoken !== undefined },
    // Keep time even during a download. Only visible motion delays auto.
    advanceSpeech(dt: number) {
      if (!animation || !voice || spoken === undefined) return false
      spoken += dt
      if (spoken >= voice.speech) {
        silence()
        return false
      }
      return animation.mouth(voice.id, mouthAt(voice.spans, spoken))
    }
  }
}

// The clock owns incremental text and motion. The UI receives page changes,
// completed text and whether the player needs to scroll before advancing.
export function createPlayback(title: string, pages: Page[], ui: Surface) {
  const ids = new Set(pages.map(p => p.id))
  const { words, art, onEnd, onEarlier } = ui
  let index: number, glyphs: ReturnType<typeof prepareLine>, elapsed: number, cursor: number, duration: number
  let paint: (progress: number) => void, complete: boolean | undefined, visibleCount: number
  let frame = 0, last = 0, auto = false, idle = 0, stopped = false
  let furthest = 0, restoreScroll: number | undefined
  let deferredReply: number | undefined
  const preload: StageImages = { upcoming: new Map(), pool: ui.imagePool }
  const animation = ui.idleSession?.attach(art, ui.idlePaused ?? ui.paused)
  const boundary = () => pages[index + 1]?.turn !== pages[index].turn
  const position = () => ({index, page: pages[index], total: pages.length, boundary: boundary()})

  function setAuto(value: boolean) {
    auto = value
    idle = 0
    ui.onAuto(auto)
  }

  function cancelFrame() {
    cancelAnimationFrame(frame)
    frame = 0
  }

  function wake() {
    if (stopped) return
    if (ui.reduced()) glyphs?.silence()
    animation?.wake()
    if (ui.paused()) {
      cancelFrame()
      // When reading pauses while idle keeps playing (e.g. hiding dialogue),
      // withdraw mouth aperture temporarily without dropping speech progress.
      if (glyphs?.speaking && ui.idlePaused && !ui.idlePaused()) animation?.silence()
      return
    }
    if (deferredReply !== undefined) {
      goTo(deferredReply)
      return
    }
    // Speed and auto controls can wake an already running page between
    // frames. Only a fresh start or resume needs a new time origin.
    if (!frame) {
      last = performance.now()
      frame = requestAnimationFrame(update)
    }
  }

  function hasUnreadLines() {
    return words.scrollTop + words.clientHeight + 2 < words.scrollHeight
  }

  function measure() {
    if (stopped || !words.clientHeight) return
    // A freshly mounted reader can still be hidden until the next layout.
    if (restoreScroll !== undefined) {
      words.scrollTop = restoreScroll
      restoreScroll = undefined
    }
    const more = hasUnreadLines()
    if (more) setAuto(false)
    ui.onOverflow(more)
  }

  function draw() {
    const n = Math.min(glyphs.length, Math.floor(cursor))
    if (visibleCount !== n) {
      const before = visibleCount
      if (visibleCount < 0) words.replaceChildren(document.createTextNode(''))
      const text = words.firstChild as Text
      text.appendData(glyphs.slice(Math.max(0, before), n))
      visibleCount = n
      // When the next line no longer fits, reveal the rest for manual scrolling.
      // Never move the reader away from the line they are reading.
      if (n < glyphs.length && words.clientHeight && hasUnreadLines()) {
        text.appendData(glyphs.slice(n))
        cursor = visibleCount = glyphs.length
      }
      glyphs.reveal(before, visibleCount)
      measure()
    }
    paint(duration ? Math.min(elapsed / duration, 1) : 1)
    const done = visibleCount === glyphs.length && elapsed >= duration
    if (complete !== done) {
      complete = done
      ui.onComplete(done)
    }
    if (complete && boundary()) setAuto(false)
  }

  function finish() {
    if (!glyphs.speaking) last = performance.now()
    elapsed = duration
    cursor = glyphs.length
    idle = 0
    draw()
  }

  function update(now: number) {
    frame = 0
    if (ui.paused() || stopped) return
    const dt = Math.max(0, now - last)
    last = now
    // A newly revealed first glyph starts at zero, even on a dropped frame.
    const waitForMouth = glyphs.advanceSpeech(dt)
    if (!complete) {
      const delay = Math.min(duration, 220)
      const writing = Math.min(dt, Math.max(0, elapsed + dt - delay))
      const ms = speeds[ui.speed()]
      elapsed += dt
      cursor = ms ? cursor + writing / ms : glyphs.length
      draw()
    } else if (auto && !boundary()) {
      idle += dt
      if (hasUnreadLines()) setAuto(false)
      else if (idle >= 1400 + 72 * glyphs.length && !waitForMouth) {
        display(index + 1)
        return
      }
    }
    if (!complete || glyphs.speaking || (auto && !boundary())) frame = requestAnimationFrame(update)
  }

  function display(next: number, mode: DisplayMode = 'play', mark?: Bookmark) {
    if (!Number.isInteger(next) || !pages[next] || stopped) return
    cancelFrame()
    glyphs?.silence()
    // A deliberate jump from the log supersedes any deferred navigation.
    deferredReply = undefined
    index = next
    furthest = Math.max(furthest, index)
    const page = pages[index]
    ui.showText()
    ui.onPage(position())
    ui.onOverflow(false)
    glyphs = prepareLine(page, animation, mode)
    duration = ui.reduced() || !index ? 0 : durations[page.motion]
    cursor = page.silent || ui.speed() === 'instant' ? glyphs.length : mark?.cursor ?? 0
    elapsed = mark?.elapsed ?? 0
    idle = 0
    paint = prepareStage(art, pages, index, preload, animation)
    visibleCount = -1
    complete = undefined
    restoreScroll = mark?.scroll ?? 0
    if (mode === 'settle' || mark?.complete) finish()
    else draw()
    wake()
  }

  function advance() {
    if (stopped) return
    if (!ui.visible()) { ui.showText(); wake(); return }
    if (!complete) return finish()
    if (hasUnreadLines()) {
      const height = Number.parseFloat(getComputedStyle(words).lineHeight)
      words.scrollTop += height * Math.max(1, Math.round(words.clientHeight / height) - 1)
      measure()
      return
    }
    if (index + 1 < pages.length) display(index + 1)
    else if (onEnd) {
      if (!ui.canEnd || ui.canEnd()) {
        glyphs.silence()
        onEnd()
      }
    } else display(0, 'restart')
  }

  function goTo(next: number) {
    if (stopped || !Number.isInteger(next) || !pages[next]) return
    setAuto(false)
    display(next, 'settle')
  }
  function back() {
    if (index > 0) goTo(index - 1)
    else onEarlier?.()
  }
  function replay() {
    if (stopped) return
    setAuto(false)
    display(index, 'restart')
  }

  function destroy() {
    stopped = true
    glyphs?.silence()
    animation?.destroy()
    cancelFrame()
    releaseImages(preload, art)
    if (ui.imagePool) art.replaceChildren()
  }

  function syncBackgrounds(state: BackgroundState) {
    if (!stopped) syncStageBackgrounds(art, preload, state)
  }

  function append(rows: unknown, source: 'reply' | 'append' | 'retain' = 'append') {
    if (stopped) return
    const batch = readStory({ title, pages: rows }, document.baseURI)
    const target = pages.length
    if (batch.pages.some(p => ids.has(p.id))) throw new TypeError('新增页重复')
    const reply = source === 'reply' && batch.pages[0].origin === 'input'
    const follow = source !== 'retain' && (reply || pages[index].turn === pages[target - 1].turn) && !ui.paused()
    for (const p of batch.pages) {
      pages.push(p)
      ids.add(p.id)
    }
    if (follow) {
      setAuto(false)
      // The sender has already read the line. Keep it complete through the
      // handoff, including at slow typing speeds.
      display(target, reply ? 'settle' : 'play')
    } else {
      // Leave a paused menu or hidden stage alone, then land on the input
      // when reading resumes, even if the tab was in the background at commit.
      if (reply) deferredReply = target
      prepareIdle(animation, pages, index)
      ui.onPage(position())
    }
  }

  function latest() {
    if (stopped) return
    setAuto(false)
    let first = pages.length - 1
    while (first && pages[first - 1].turn === pages[first].turn) first--
    display(first, first > furthest ? 'restart' : 'restore')
  }

  function bookmark(): Bookmark {
    return { id: pages[index].id, furthest: pages[furthest].id, scroll: restoreScroll ?? words.scrollTop,
      cursor, elapsed, complete: !!complete }
  }
  function start(initial: number, mark?: Bookmark, settled = false) {
    if (mark) furthest = pages.findIndex(p => p.id === mark.furthest)
    const saved = mark?.id === pages[initial].id ? mark : undefined
    display(initial, settled ? 'settle' : saved ? 'restore' : 'restart', saved)
  }
  return { advance, back, replay, goTo, latest, append, wake, setAuto, destroy, measure,
    silence: () => glyphs?.silence(),
    start, bookmark, syncBackgrounds, furthest: () => furthest, current: () => pages[index].id }
}
