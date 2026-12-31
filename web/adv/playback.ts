import { pageTiming } from './motion.ts'
import { graphemeEnds, pageText } from './line.ts'
import { portraits } from './portraits.ts'
import { mouthAt, pageSpeech, phraseTime } from './speech.ts'
import { prepareIdle, prepareStage, releaseImages, syncBackgrounds as syncStageBackgrounds, type StageImages } from './stage.ts'
import type { BackgroundState } from '../protocol/boundary.ts'
import type { IdleSession, IdleStage } from './idle.ts'
import { readStory, type Page } from './story.ts'

const speeds = { slow: 82, normal: 47, fast: 22, instant: 0 }
// Also leave this much time for the last visible transition before auto advance.
const expressionGap = 600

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
  onLineVisible?(visible: boolean): void
  onAuto(auto: boolean): void
  onComplete(complete: boolean): void
  onOverflow(more: boolean): void
  canEnd?: () => boolean
  onEnd?: () => void
  onEarlier?: () => void
}

type DisplayMode = 'play' | 'restart' | 'reply' | 'settle' | 'restore'

// The typewriter, mouth and expressions use the same table of UTF-16 ends, so a
// reaction can never split a grapheme. The validated phrase is unique in the
// spoken suffix, but may also occur in the preceding action.
function prepareLine(page: Page, previous: Page | undefined, animation: IdleStage | undefined, mode: DisplayMode) {
  const text = pageText(page)
  const ends = graphemeEnds(text)
  const resume = mode === 'restore' || mode === 'settle'
  const voice = animation && !resume ? pageSpeech(page, text, ends) : undefined
  let speaker = voice?.id
  let at = 0, first = true, started: number | undefined
  function silence() {
    if (speaker && started !== undefined) animation?.silence()
    speaker = undefined
  }

  const actors = (animation ? page.actors : []).map(({id, expression}) => {
    const prior = previous?.actors.find(actor => actor.id === id)?.expression
    const inherited = prior?.after.at(-1)?.target ?? prior?.initial ?? portraits.expressions.neutral
    const inheritedEye = prior ? (prior.after.length ? prior.after.at(-1)!.eye : prior.initial_eye) : null
    const current = expression?.initial ?? null
    const currentEye = expression?.initial_eye ?? null
    // A changed page-start target participates in spacing even on replay.
    // Simply carrying over a pose must not delay the first reaction.
    const last = !resume && current && (current !== inherited || currentEye !== inheritedEye) ? 0 : undefined
    const events = (expression?.after ?? []).map(({phrase, target, eye}) => {
      const start = text.lastIndexOf(phrase)
      const end = ends.find(boundary => boundary >= start + phrase.length)!
      return {end, target, eye, time: voice && phraseTime(voice.spans, start, end)}
    })
    return {id, current, currentEye, last, events, next: 0}
  })
  type Actor = typeof actors[number]
  const pending = (actor: Actor) => actor.next < actor.events.length
  const transitioning = (actor: Actor) => actor.last !== undefined && at - actor.last < expressionGap

  // Consider all events due at this frame together, including text revealed
  // by the same dropped frame. Never consume a delayed event until eligible.
  function react(actor: Actor, visible: number, spoken: number | undefined) {
    const {id, events, next} = actor
    let through = next
    while (through < events.length) {
      const {end, time} = events[through]
      if (end > visible || (time !== undefined && (spoken === undefined || spoken < time))) break
      through++
    }
    if (first && resume) {
      // Bookmarks carry the text cursor but no speech phase.
      actor.next = through
      if (through) {
        actor.current = events[through - 1].target
        actor.currentEye = events[through - 1].eye
      }
    }
    if (first) animation?.expression(id, actor.current, actor.currentEye, mode !== 'play')
    if (through === actor.next || transitioning(actor)) return
    const {target, eye} = events[through - 1]
    const changed = target !== actor.current || eye !== actor.currentEye
    actor.next = through
    if (changed) {
      actor.current = target
      actor.currentEye = eye
      actor.last = at
      animation?.expression(id, target, eye, false)
    }
  }

  return {
    length: ends.length - 1,
    slice: (from: number, to = ends.length - 1) => text.slice(ends[from], ends[to]),
    advanceClock(dt: number) {
      if (animation && dt > 0) at += dt
    },
    advance(dt: number, through: number) {
      if (!animation) return false
      at += dt
      const visible = ends[through]
      // The first spoken glyph starts at zero even after manual completion.
      if (voice && started === undefined && visible > voice.offset) started = at
      const spoken = started === undefined ? undefined : at - started
      for (const actor of actors) if (first || pending(actor)) react(actor, visible, spoken)
      first = false
      // Process end-of-line targets before closing the mouth. Later text
      // reveals still see the elapsed speech time.
      if (voice && speaker && spoken !== undefined) {
        if (spoken >= voice.speech) silence()
        else if (dt > 0 && spoken > 0) return animation.mouth(speaker, mouthAt(voice.spans, spoken))
      }
      return false
    },
    silence,
    get started() { return started !== undefined },
    get speaking() { return !!speaker && started !== undefined },
    get pending() { return actors.some(pending) },
    get waiting() {
      return actors.some(actor => (pending(actor) || transitioning(actor)) && animation?.canPresent(actor.id))
    },
    leave() {
      silence()
      // Navigation can abandon a covered page before its first reaction.
      if (first) return
      let restore = false
      for (const actor of actors) {
        if (!pending(actor) && !transitioning(actor)) continue
        if (actor.events.length) {
          const final = actor.events.at(-1)!
          actor.current = final.target
          actor.currentEye = final.eye
        }
        actor.next = actor.events.length
        actor.last = undefined
        animation?.expression(actor.id, actor.current, actor.currentEye, true)
        restore = true
      }
      // An exiting actor freezes its canvas, so settle before rebinding.
      if (restore) animation?.sync()
    }
  }
}

// The clock owns incremental text and motion. The UI receives page changes,
// completed text and whether the player needs to scroll before advancing.
export function createPlayback(title: string, pages: Page[], ui: Surface) {
  const ids = new Set(pages.map(p => p.id))
  const { words, art, onEnd, onEarlier } = ui
  let index: number, glyphs: ReturnType<typeof prepareLine>, elapsed: number, cursor: number
  let timing: ReturnType<typeof pageTiming>, lineVisible: boolean | undefined
  let paint: (progress: number, restoring: boolean, paused: boolean) => void, complete: boolean | undefined, visibleCount: number
  let frame = 0, last = 0, auto = false, idle = 0, stopped = false, wasPaused = false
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

  function scheduleFrame() {
    const line = glyphs
    frame = requestAnimationFrame(now => {
      if (line === glyphs) update(now)
    })
  }

  // Once rAF stops on an idle completed page, keep the expression clock in sync
  // with unpaused wall time without running a background rAF loop.
  function flushIdleClock() {
    if (!glyphs || frame || wasPaused) return
    const now = performance.now()
    const dt = Math.max(0, now - last)
    if (dt > 0) glyphs.advanceClock(dt)
    last = now
  }

  function wake() {
    if (stopped) return
    if (ui.reduced() && glyphs) {
      glyphs.silence()
      if (elapsed < timing.duration) {
        elapsed = timing.duration
        animation?.stopLift()
        draw()
      }
    }
    animation?.wake()
    if (ui.paused()) {
      flushIdleClock()
      wasPaused = true
      cancelFrame()
      // When reading pauses while idle keeps playing (e.g. hiding dialogue),
      // withdraw mouth aperture temporarily without dropping speech progress.
      if (glyphs?.speaking && ui.idlePaused && !ui.idlePaused()) animation?.silence()
      return
    }
    if (!frame) {
      if (wasPaused || !glyphs) last = performance.now()
      else flushIdleClock()
    }
    wasPaused = false
    if (deferredReply !== undefined) {
      goTo(deferredReply, 'reply')
      return
    }
    // Speed and auto controls can wake an already running page between
    // frames. Only a fresh start or resume needs a new time origin.
    if (!frame) scheduleFrame()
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

  function draw(dt = 0, restoring = false) {
    const {duration, lineStart, reactionStart} = timing
    const ready = elapsed >= lineStart
    if (ready !== lineVisible) {
      lineVisible = ready
      ui.onLineVisible?.(ready)
    }
    const n = ready ? Math.min(glyphs.length, Math.floor(cursor)) : 0
    if (visibleCount !== n) {
      const before = visibleCount
      if (visibleCount < 0) words.replaceChildren(document.createTextNode(''))
      const text = words.firstChild as Text
      text.appendData(glyphs.slice(Math.max(0, before), n))
      visibleCount = n
      // When the next line no longer fits, reveal the rest for manual scrolling.
      // Never move the reader away from the line they are reading.
      if (ready && !restoring && n < glyphs.length && words.clientHeight && hasUnreadLines()) {
        text.appendData(glyphs.slice(n))
        cursor = visibleCount = glyphs.length
      }
      measure()
    }
    // Keep the preceding expression until the reveal. A dropped frame
    // crossing the hold contributes only its visible tail to the line clock.
    if (elapsed >= reactionStart) glyphs.advance(Math.min(dt, elapsed - reactionStart), visibleCount)
    paint(duration ? Math.min(elapsed / duration, 1) : 1, restoring, ui.paused())
    const done = visibleCount === glyphs.length && elapsed >= duration && !animation?.lifting()
    if (complete !== done) {
      complete = done
      ui.onComplete(done)
    }
    if (complete && boundary()) setAuto(false)
  }

  function finish() {
    animation?.stopLift()
    if (!glyphs.started) last = performance.now()
    elapsed = timing.duration
    cursor = glyphs.length
    idle = 0
    draw()
  }

  function update(now: number) {
    frame = 0
    if (stopped) return
    if (ui.paused()) {
      wasPaused = true
      return
    }
    wasPaused = false
    const dt = Math.max(0, now - last)
    last = now
    if (!complete) {
      const delay = timing.blackout ? timing.lineStart : Math.min(timing.actorDuration, 220)
      const writing = Math.min(dt, Math.max(0, elapsed + dt - delay))
      const ms = speeds[ui.speed()]
      elapsed += dt
      cursor = ms ? cursor + writing / ms : glyphs.length
      draw(dt)
    } else {
      const waitForMouth = glyphs.advance(dt, visibleCount)
      if (auto && !boundary()) {
        idle += dt
        if (hasUnreadLines()) setAuto(false)
        else if (idle >= 1400 + 72 * glyphs.length && !waitForMouth && !glyphs.waiting) {
          display(index + 1)
          return
        }
      }
    }
    if (!complete || glyphs.speaking || glyphs.pending || (auto && !boundary())) scheduleFrame()
  }

  function display(next: number, mode: DisplayMode = 'play', mark?: Bookmark) {
    if (!Number.isInteger(next) || !pages[next] || stopped) return
    // Only sequential playback or an explicit replay uses the preceding shot.
    // Direct mounts, bookmark restores, and history jumps settle on the target.
    const replaying = next === index && mode === 'restart'
    const connected = replaying || (index === next - 1 && mode !== 'restore')
    animation?.stopLift()
    if (next === index) {
      cancelFrame()
      glyphs.silence()
    } else {
      if (!ui.paused()) flushIdleClock()
      cancelFrame()
      glyphs?.leave()
    }
    // A deliberate jump from the log supersedes any deferred navigation.
    deferredReply = undefined
    index = next
    furthest = Math.max(furthest, index)
    const page = pages[index]
    ui.showText()
    ui.onPage(position())
    ui.onOverflow(false)
    const previous = page.transition && !connected ? undefined : pages[index - 1]
    glyphs = prepareLine(page, previous, animation, mode)
    timing = pageTiming(previous ?? page, page)
    cursor = mark?.cursor ?? (mode === 'reply' || page.silent || ui.speed() === 'instant' ? glyphs.length : 0)
    elapsed = ui.reduced() || (mark && page.transition && !connected) ? timing.duration : mark?.elapsed ?? 0
    idle = 0
    paint = prepareStage(art, pages, index, preload, animation, timing)
    visibleCount = -1
    complete = undefined
    restoreScroll = mark?.scroll ?? 0
    if (mode === 'settle' || (mode === 'reply' && !timing.transition && !page.staging?.moves.length) || mark?.complete) {
      finish()
    } else {
      // A replay may already have the target expression on the shared canvas.
      if (animation && previous && elapsed < timing.reactionStart && replaying) {
        for (const {id, expression} of previous.actors) {
          const end = expression?.after.at(-1)
          animation.expression(id, end?.target ?? expression?.initial ?? null,
            end ? end.eye : expression?.initial_eye ?? null, true)
        }
      }
      draw(0, mode === 'restore')
    }
    last = performance.now()
    wasPaused = ui.paused()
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
        if (!ui.paused()) flushIdleClock()
        cancelFrame()
        glyphs.leave()
        onEnd()
      }
    } else display(0, 'restart')
  }

  // A reply handoff shows all the text like a history jump, but plays the
  // listeners' reactions like instant text on any other new page.
  function goTo(next: number, mode: 'settle' | 'reply' = 'settle') {
    if (stopped || !Number.isInteger(next) || !pages[next]) return
    setAuto(false)
    display(next, mode)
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
    const sent = source === 'reply' && batch.pages[0].origin === 'input'
    const follow = source !== 'retain' && (sent || pages[index].turn === pages[target - 1].turn) && !ui.paused()
    for (const p of batch.pages) {
      pages.push(p)
      ids.add(p.id)
    }
    if (follow) {
      setAuto(false)
      display(target, sent ? 'reply' : 'play')
    } else {
      // Leave a paused menu or hidden stage alone, then land on the input
      // when reading resumes, even if the tab was in the background at commit.
      if (sent) deferredReply = target
      prepareIdle(animation, pages, index)
      ui.onPage(position())
    }
  }

  function latest() {
    if (stopped) return
    setAuto(false)
    let first = pages.length - 1
    while (first && pages[first - 1].turn === pages[first].turn) first--
    display(first, first > furthest ? 'restart' : 'settle')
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
