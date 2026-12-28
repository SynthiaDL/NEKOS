import { isCurveLift, type Lift } from './idle-format.ts'

// Absolute driver time, including fractional frames. Interpolate only between
// adjacent samples so a delayed draw cannot overshoot a peak or replay a step.
export function liftHeight(lift: Lift, frame: number): number {
  if (!(frame > 0)) return 0
  if (isCurveLift(lift)) {
    const h = lift.heightsMilli
    if (frame >= h.length - 1) return 0
    const i = Math.floor(frame)
    return (h[i] + (h[i + 1] - h[i]) * (frame - i)) / 1000
  }
  if (frame >= lift.fallbackFrames) return 0
  return lift.fallbackHeight * Math.sin(Math.PI * frame / lift.fallbackFrames) ** 2
}
