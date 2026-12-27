import { reactionText } from './line.ts'
import { portraits } from './portraits.ts'
import type { Page } from './story.ts'

// Times are in milliseconds from the first displayed dialogue grapheme.
// Contacts are short closures relative to their own span's start.
type Span = { start: number, end: number, strength: number, count: number, contacts: number[] }

// Empirical Mandarin pacing constants (milliseconds).
const INITIAL_LEAD_MS = 70
const LEADING_ELLIPSIS_PAUSE_MS = 500
const ELLIPSIS_GAP_THRESHOLD_MS = 600

// Per-span duration model: round(count * CHAR_MS + SPAN_BASE_MS + SHORT_SPAN_BOOST_MS / count),
// floored at MIN_SPAN_MS, plus isolated short-answer settling, accent emphasis and drawl hold.
const MIN_SPAN_MS = 600
const CHAR_MS = 213
const SPAN_BASE_MS = 112
const SHORT_SPAN_BOOST_MS = 206
const ISOLATED_BASE_MS = 410
const ISOLATED_DECAY_PER_CHAR_MS = 27
const DRAWL_EXTRA_MS = 320

// Indexed by accent level: 0 = neutral, 1 = ellipsis, 2 = question, 3 = exclamation.
const ACCENT_EXTRA_MS = [0, 0, 88, 145] as const
// Peak target mouth aperture in FreeMote's `face_talk` variable range [0, MAX_APERTURE].
const MAX_APERTURE = 5
const ACCENT_STRENGTH = [2.68, 2.22, 3.12, 4.25] as const

// Inter-span pauses by punctuation class (milliseconds).
const PAUSE_MS = {
  ellipsis: 670,
  question: 510,
  period: 495,
  exclamation: 480,
  semicolon: 395,
  comma: 306,
  drawl: 285,
  enumComma: 218,
} as const

// Deterministic spacing for intra-span lip-contact closures (milliseconds).
// Multipliers vary closure placement by clause length and index without RNG.
const FIRST_CONTACT_BASE_MS = 415
const FIRST_CONTACT_SPREAD_MS = 377
const CONTACT_STEP_BASE_MS = 670
const CONTACT_STEP_SPREAD_MS = 459
const CONTACT_END_MARGIN_MS = 200

// Envelope attack/release ramps and lip-contact dip geometry (milliseconds).
// A contact holds at 0 within CONTACT_HOLD_MS of its center and ramps back to 1 at CONTACT_OUTER_MS.
const ATTACK_MS = 74
const RELEASE_MS = 94
const FINAL_RELEASE_MS = 145
const CONTACT_OUTER_MS = 84
const CONTACT_HOLD_MS = 23

// Three incommensurate sine harmonics (Hz) add organic motion inside open spans while staying
// strictly positive in [0.584, 1.056], avoiding accidental zero crossings between contacts.
const BEND_BASE = .82
const BEND_HARMONICS = [
  { amp: .105, hz: .93 },
  { amp: .078, hz: 3.83 },
  { amp: .053, hz: 6.63 },
] as const

export function pageSpeech(page: Page, displayed: string) {
  if (page.origin !== 'body' || !page.speaker || page.silent) return
  // The saved shot already excludes that turn's viewpoint. page.player is
  // historical input text, and today's viewpoint may be someone else.
  const id = portraits.speakerId(page.speaker)
  if (!id || !page.actors.some(actor => actor.id === id)) return

  const suffix = reactionText(page).trimStart()
  // The dialogue grammar allows a single leading action. Don't voice
  // narration or guess which parts of mixed markup are spoken.
  if (!suffix || !displayed.endsWith(suffix) || page.text.startsWith('[') ||
      suffix.startsWith('###') || /[*\[\]]/.test(suffix)) return
  const offset = displayed.length - suffix.length
  const { spans, speech } = plan(suffix)
  if (speech) return { id, offset, spans, speech }
}

// Estimate Mandarin pacing from character counts. A punctuation run takes
// the longest pause and strongest accent independently.
export function plan(text: string) {
  const spans: Span[] = []
  const chars = Array.from(text.normalize('NFC'))
  let count = 0, gap = 0, force = 0, drawl = false
  let cursor = INITIAL_LEAD_MS

  function emit(last: boolean) {
    if (!count) return
    const start = cursor
    const extra = ACCENT_EXTRA_MS[force]
    // Let a short standalone answer settle on its final vowel.
    const isolated = last && !spans.length ? Math.max(0, ISOLATED_BASE_MS - ISOLATED_DECAY_PER_CHAR_MS * count) : 0
    const duration = Math.max(MIN_SPAN_MS, Math.round(count * CHAR_MS + SPAN_BASE_MS + SHORT_SPAN_BOOST_MS / count) + isolated) +
      extra + (drawl ? DRAWL_EXTRA_MS : 0)
    const strength = ACCENT_STRENGTH[force]
    const contacts: number[] = []
    let at = FIRST_CONTACT_BASE_MS + (count * 73 + spans.length * 133) % FIRST_CONTACT_SPREAD_MS
    while (at < duration - CONTACT_END_MARGIN_MS) {
      contacts.push(at)
      at += CONTACT_STEP_BASE_MS + (contacts.length * 181 + count * 47) % CONTACT_STEP_SPREAD_MS
    }
    spans.push({ start, end: start + duration, strength, count, contacts })
    cursor += duration + gap
    count = 0
  }

  for (let i = 0; i < chars.length; i++) {
    const c = chars[i]
    if (/[\p{L}\p{N}]/u.test(c)) {
      if (gap) {
        if (count) emit(false)
        else if (gap >= ELLIPSIS_GAP_THRESHOLD_MS) cursor += LEADING_ELLIPSIS_PAUSE_MS // Leading ellipsis.
        gap = force = 0
        drawl = false
      }
      count++
      continue
    }
    if (/[.,，]/.test(c) && /\d/.test(chars[i - 1] ?? '') && /\d/.test(chars[i + 1] ?? '')) continue
    let wait: number, accent = 0
    if (c === '…' || (c === '.' && chars[i + 1] === '.')) {
      while (chars[i + 1] === c) i++
      wait = PAUSE_MS.ellipsis
      accent = 1
    } else if (/[！!]/.test(c)) {
      wait = PAUSE_MS.exclamation
      accent = 3
    } else if (/[？?]/.test(c)) {
      wait = PAUSE_MS.question
      accent = 2
    } else if (/[。．.\n]/.test(c)) wait = PAUSE_MS.period
    else if (/[，,、]/.test(c)) wait = c === '、' ? PAUSE_MS.enumComma : PAUSE_MS.comma
    else if (/[；;：:—]/.test(c)) wait = PAUSE_MS.semicolon
    else if (/[～~〜]/.test(c)) {
      drawl = true
      wait = PAUSE_MS.drawl
    } else continue
    gap = Math.max(gap, wait)
    force = Math.max(force, accent)
  }
  emit(true)
  return { spans, speech: spans.at(-1)?.end ?? 0 }
}

function smooth(value: number) {
  const x = Math.min(1, Math.max(0, value))
  return x * x * (3 - 2 * x)
}

export function mouthAt(spans: readonly Span[], ms: number) {
  const i = spans.findIndex(s => ms >= s.start && ms < s.end)
  if (i < 0) return 0
  const span = spans[i], t = ms - span.start
  const edge = smooth(t / ATTACK_MS) * smooth((span.end - ms) / (i === spans.length - 1 ? FINAL_RELEASE_MS : RELEASE_MS))
  let closure = 1
  for (const at of span.contacts) {
    const distance = Math.abs(t - at)
    if (distance < CONTACT_OUTER_MS) closure *= smooth((distance - CONTACT_HOLD_MS) / (CONTACT_OUTER_MS - CONTACT_HOLD_MS))
  }
  const phase = t / 1000 * Math.PI * 2
  const bend = BEND_BASE +
    BEND_HARMONICS[0].amp * Math.sin(phase * BEND_HARMONICS[0].hz + i) +
    BEND_HARMONICS[1].amp * Math.sin(phase * BEND_HARMONICS[1].hz + i) +
    BEND_HARMONICS[2].amp * Math.sin(phase * BEND_HARMONICS[2].hz + span.count)
  return Math.min(MAX_APERTURE, span.strength * bend * edge * closure)
}
