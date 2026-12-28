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

export type Lift = {timeline: string, fallbackHeight: number, fallbackFrames: number}

export function isLift(value: unknown): value is Lift {
  if (!value || typeof value !== 'object' || Array.isArray(value) || Object.keys(value).length !== 3 ||
      !Object.hasOwn(value, 'timeline') || !Object.hasOwn(value, 'fallbackHeight') || !Object.hasOwn(value, 'fallbackFrames')) {
    return false
  }
  const {timeline, fallbackHeight, fallbackFrames} = value as Record<string, unknown>
  return isTimelineName(timeline) &&
    typeof fallbackHeight === 'number' && Number.isInteger(fallbackHeight) && fallbackHeight >= 1 && fallbackHeight <= 30 &&
    typeof fallbackFrames === 'number' && Number.isInteger(fallbackFrames) && fallbackFrames >= 2 && fallbackFrames <= 255
}
