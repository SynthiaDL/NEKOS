import { connectedComponents, resizeRgbaBilinear, type RgbaImage } from './pixels.ts'
import type { ActorSpec } from '../contracts/spec.ts'

export class MatteError extends Error {}

export type Box = { left: number; top: number; width: number; height: number }
export function bounds(mask: Uint8Array, w: number): Box {
  let x0 = w,
    y0 = mask.length / w,
    x1 = -1,
    y1 = -1
  for (let i = 0; i < mask.length; i++)
    if (mask[i]) {
      const x = i % w,
        y = Math.floor(i / w)
      x0 = Math.min(x0, x)
      y0 = Math.min(y0, y)
      x1 = Math.max(x1, x)
      y1 = Math.max(y1, y)
    }
  if (x1 < 0) throw new MatteError('原画前景区域为空')
  return { left: x0, top: y0, width: x1 + 1 - x0, height: y1 + 1 - y0 }
}

export function crop(img: RgbaImage, r: Box) {
  const buf = new Uint8Array(r.width * r.height * 4)
  for (let y = 0; y < r.height; y++) {
    const offset = ((y + r.top) * img.width + r.left) * 4
    buf.set(img.rgba.subarray(offset, offset + r.width * 4), y * r.width * 4)
  }
  return buf
}

function neighbours(i: number, w: number, n: number, visit: (j: number) => void) {
  if (i % w) visit(i - 1)
  if (i % w !== w - 1) visit(i + 1)
  if (i >= w) visit(i - w)
  if (i + w < n) visit(i + w)
}

const tolerance = 5
const enclosedTolerance = 2

// A resampling lobe outside a dark contour can be lighter than the matte.
// Interpreting that pixel as ink amplifies the overshoot into white dots.
// Only discount a thin, exterior overshoot in the opposite colour direction
// to the adjacent stroke. Keep actual whites, interior detail and alpha art.
function ringing(
  rgba: Uint8Array, bg: number[], fg: Uint8Array, diff: Uint8Array,
  w: number, i: number,
) {
  const at = 4 * i
  if (rgba[at + 3] !== 255 || diff[i] <= tolerance || diff[i] > 4 * tolerance) return false
  const r = rgba[at] - bg[0], g = rgba[at + 1] - bg[1], b = rgba[at + 2] - bg[2]
  if (Math.min(r, g, b) < 0 || Math.min(rgba[at], rgba[at + 1], rgba[at + 2]) === 255) return false
  const energy = r * r + g * g + b * b
  for (const step of [1, -1, w, -w]) {
    const outside = i - step
    if (fg[outside] !== 0 || diff[outside] > tolerance) continue
    if (Math.abs(step) === 1 && Math.floor(outside / w) !== Math.floor(i / w)) continue
    for (const distance of [1, 2]) {
      const inner = i + step * distance
      if (!fg[inner] || (Math.abs(step) === 1 && Math.floor(inner / w) !== Math.floor(i / w))) break
      const p = inner * 4
      const x = bg[0] - rgba[p], y = bg[1] - rgba[p + 1], z = bg[2] - rgba[p + 2]
      const ink = x * x + y * y + z * z
      const dot = x * r + y * g + z * b
      if (ink >= 9 * energy && dot > 0 && dot * dot >= 0.9 * energy * ink) return true
    }
  }
  return false
}

export function foreground(img: RgbaImage) {
  const { width: w, height: h, rgba } = img
  const n = w * h
  const corners = [0, w - 1, n - w, n - 1]
  if (corners.every((i) => rgba[4 * i + 3] === 0)) return rgba.slice()
  const bg = [0, 1, 2].map((c) => corners.map((i) => rgba[4 * i + c]).sort((a, b) => a - b)[1])
  const diff = new Uint8Array(n),
    plain = new Uint8Array(n),
    fg = new Uint8Array(n)
  for (let i = 0; i < n; i++) {
    const j = i * 4
    diff[i] = Math.max(Math.abs(rgba[j] - bg[0]), Math.abs(rgba[j + 1] - bg[1]), Math.abs(rgba[j + 2] - bg[2]))
    plain[i] = Number(diff[i] <= tolerance || !rgba[j + 3])
    fg[i] = 1
  }
  // Keep white fabric and specular highlights enclosed by coloured outlines.
  connectedComponents(plain, w, h, (points) => {
    let edge = false,
      count = 0,
      core = 0
    for (const i of points) {
      if (i < w || i >= n - w || i % w === 0 || i % w === w - 1) edge = true
      if (diff[i] <= 4) count++
      if (diff[i] <= enclosedTolerance || !rgba[4 * i + 3]) core++
    }
    // Enclosed gaps between limbs contain real background pixels. A
    // cream hem can be very close to the background across its entire
    // length, but contains no such core. Preserve the artist's original.
    if (edge || (points.length >= 20 && count / points.length > 0.85 && core * 2 >= points.length))
      for (const i of points) fg[i] = 0
  })
  connectedComponents(fg, w, h, (points) => {
    if (points.length < 24) for (const i of points) fg[i] = 0
  })
  // Test against one immutable mask so that removing a fringe cannot walk
  // inwards through a pale garment. Only touch the derived foreground.
  const fringe: number[] = []
  for (let i = 0; i < n; i++)
    if (fg[i] && ringing(rgba, bg, fg, diff, w, i)) fringe.push(i)
  for (const i of fringe) fg[i] = 0
  const out = rgba.slice()
  for (let i = 0; i < n; i++) {
    const at = i * 4
    if (!fg[i]) {
      out.fill(0, at, at + 4)
      continue
    }
    let peak = 0,
      border = false
    neighbours(i, w, n, (j) => {
      if (!fg[j]) border = true
      peak = Math.max(peak, diff[j])
    })
    if (!border || peak <= diff[i] || diff[i] === 0) continue
    // Recover a coverage estimate from the local ink colour and unmix
    // the original matte. Clamp alpha to keep every channel representable.
    let a = diff[i] / peak
    for (let c = 0; c < 3; c++) {
      const d = rgba[at + c] - bg[c]
      if (d) a = Math.max(a, d / (d < 0 ? -bg[c] : 255 - bg[c]))
    }
    const alpha = Math.min(255, Math.max(24, Math.ceil(a * 255)))
    for (let c = 0; c < 3; c++)
      out[at + c] = Math.min(255, Math.max(0, Math.round(bg[c] + ((rgba[at + c] - bg[c]) * 255) / alpha)))
    out[at + 3] = alpha
  }
  return out
}

function alphaBounds(rgba: Uint8Array, width: number) {
  const mask = new Uint8Array(rgba.length / 4)
  for (let i = 0; i < mask.length; i++) mask[i] = rgba[4 * i + 3]
  return bounds(mask, width)
}

export function project(spec: ActorSpec, source: RgbaImage) {
  const { width: w, height: h } = spec.canvas
  const native = { ...source, rgba: foreground(source) }
  const box = alphaBounds(native.rgba, source.width)
  if (
    box.left === 0 ||
    box.top === 0 ||
    box.left + box.width === source.width ||
    box.top + box.height === source.height
  )
    throw new MatteError('图像触边或不是可分离的纯色背景')
  const preferred = Math.min(
    (w - 2 * spec.margin - 4) / box.width,
    (h - 2 * spec.margin - 4) / box.height,
    w / source.width,
    h / source.height,
  )
  // Leave room for the whole source on the far side when the silhouette
  // needs shifting away from either edge. Test the rounded length first:
  // a fractional limit must not disturb a previously valid registration.
  function fit(canvas: number, size: number, start: number, end: number) {
    const reach = Math.max(size - start, end)
    const limit = Math.floor(((canvas - spec.margin - 1) * size) / reach)
    return Math.round(size * preferred) > limit ? limit / size : preferred
  }
  const scale = Math.min(
    fit(w, source.width, box.left, box.left + box.width),
    fit(h, source.height, box.top, box.top + box.height),
  )
  const width = Math.round(source.width * scale),
    height = Math.round(source.height * scale)
  if (width < 1 || height < 1) throw new MatteError('画布扣除安全留白后无法容纳等比原画')
  // Preserve the artist's registration. Recentring each silhouette would
  // move the entire actor when an arm extends to the side.
  const left = Math.min(
    Math.max(Math.round((w - width) / 2), spec.margin + 1 - Math.floor((box.left * width) / source.width)),
    w - spec.margin - 1 - Math.ceil(((box.left + box.width) * width) / source.width),
  )
  const top = Math.min(
    Math.max(Math.round((h - height) / 2), spec.margin + 1 - Math.floor((box.top * height) / source.height)),
    h - spec.margin - 1 - Math.ceil(((box.top + box.height) * height) / source.height),
  )
  const scaled = resizeRgbaBilinear(native.rgba, source.width, source.height, width, height)
  // Bilinear sampling can expand the visible contour or erase a tiny subject.
  const visible = scaled === native.rgba ? box : alphaBounds(scaled, width)
  if (
    left + visible.left < spec.margin ||
    top + visible.top < spec.margin ||
    left + visible.left + visible.width > w - spec.margin ||
    top + visible.top + visible.height > h - spec.margin
  )
    throw new MatteError('原画缩放后侵入安全留白')
  // This derived canvas starts transparent. Preserve all visible samples
  // verbatim, leaving hidden RGB on the original only.
  const rgba = new Uint8Array(w * h * 4)
  for (let y = visible.top; y < visible.top + visible.height; y++) {
    let to = ((y + top) * w + left + visible.left) * 4
    const start = (y * width + visible.left) * 4
    for (let from = start; from < start + visible.width * 4; from += 4, to += 4) {
      if (!scaled[from + 3]) continue
      rgba[to] = scaled[from]
      rgba[to + 1] = scaled[from + 1]
      rgba[to + 2] = scaled[from + 2]
      rgba[to + 3] = scaled[from + 3]
    }
  }
  return { image: { width: w, height: h, rgba }, transform: { left, top, width, height } }
}
