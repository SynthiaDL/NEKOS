export const MAX_FRAME_HEADER_BYTES = 8 * 1024

// Match Rust str::chars, including astral characters and excluding lone surrogates.
export function isTimelineName(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0 && value.trim() === value &&
    Array.from(value).length <= 128 && !/[\p{Cc}\p{Cs}]/u.test(value)
}

export const SPECIAL_EYE_SLOTS = new Set([30, 32, 34, 36])

export function isSpecialEyeSlot(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && SPECIAL_EYE_SLOTS.has(value)
}

export type NativeLift = {timeline: string, fallbackHeight: number, fallbackFrames: number}
export type CurveLift = {heightsMilli: readonly number[]}
export type Lift = NativeLift | CurveLift

export function isCurveLift(lift: Lift): lift is CurveLift {
  return Object.hasOwn(lift, 'heightsMilli')
}

export function isLift(value: unknown): value is Lift {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false
  if (Object.hasOwn(value, 'heightsMilli')) {
    const h = (value as Record<string, unknown>).heightsMilli
    if (Object.keys(value).length !== 1 || !Array.isArray(h) || h.length < 3 || h.length > 256 ||
        h[0] !== 0 || h.at(-1) !== 0 || typeof h[1] !== 'number' || !(h[1] > 0)) return false
    // A single apex. Only the settled tail may repeat.
    let falling = false
    for (let i = 1; i < h.length; i++) {
      if (!Number.isInteger(h[i]) || h[i] < 0 || h[i] > 30000) return false
      if (h[i] < h[i-1]) falling = true
      else if ((falling || h[i] === h[i-1]) && h[i] !== 0) return false
    }
    return true
  }
  if (Object.keys(value).length !== 3 ||
      !Object.hasOwn(value, 'timeline') || !Object.hasOwn(value, 'fallbackHeight') || !Object.hasOwn(value, 'fallbackFrames')) {
    return false
  }
  const {timeline, fallbackHeight, fallbackFrames} = value as Record<string, unknown>
  return isTimelineName(timeline) &&
    typeof fallbackHeight === 'number' && Number.isInteger(fallbackHeight) && fallbackHeight >= 1 && fallbackHeight <= 30 &&
    typeof fallbackFrames === 'number' && Number.isInteger(fallbackFrames) && fallbackFrames >= 2 && fallbackFrames <= 255
}
