import type { FrameSpec } from '../contracts/spec.ts'
import { resizeRgbaBilinear, type RgbaImage } from './pixels.ts'

export type Box = { left: number; top: number; width: number; height: number }

// A directly generated PNG can have faint nonzero coverage in the margin.
// This cutoff is for geometry only. Never rewrite the source or its alpha.
const maxBackgroundAlpha = 3

function alphaBounds(rgba: Uint8Array, width: number): Box {
  let left = width, top = rgba.length / (4 * width), right = -1, bottom = -1
  for (let i = 0; i < rgba.length; i += 4) {
    if (rgba[i + 3] <= maxBackgroundAlpha) continue
    const x = (i / 4) % width
    const y = Math.floor(i / (4 * width))
    left = Math.min(left, x)
    top = Math.min(top, y)
    right = Math.max(right, x)
    bottom = Math.max(bottom, y)
  }
  if (right < 0) throw new Error('原画前景区域为空')
  return { left, top, width: right - left + 1, height: bottom - top + 1 }
}

export function artworkBounds(source: RgbaImage) {
  const box = alphaBounds(source.rgba, source.width)
  if (!box.left || !box.top || box.left + box.width === source.width || box.top + box.height === source.height)
    throw new Error('原画须为透明背景 PNG，人物与道具不得触边')
  return box
}

export function crop(img: RgbaImage, r: Box) {
  const buf = new Uint8Array(r.width * r.height * 4)
  for (let y = 0; y < r.height; y++) {
    const offset = ((y + r.top) * img.width + r.left) * 4
    buf.set(img.rgba.subarray(offset, offset + r.width * 4), y * r.width * 4)
  }
  return buf
}

// Render opaque comparison views directly from straight alpha at the original size.
export function composite(source: RgbaImage, background: 'black' | 'white'): RgbaImage {
  const { width, height, rgba } = source
  const out = new Uint8Array(rgba.length)
  for (let i = 0; i < rgba.length; i += 4) {
    const alpha = rgba[i + 3]
    const base = background === 'white' ? 255 - alpha : 0
    for (let c = 0; c < 3; c++) out[i + c] = base + Math.round(rgba[i + c] * alpha / 255)
    out[i + 3] = 255
  }
  return { width, height, rgba: out }
}

export function project(spec: FrameSpec, source: RgbaImage) {
  const { width: w, height: h } = spec.canvas
  const box = artworkBounds(source)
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
  if (width < 1 || height < 1) throw new Error('画布扣除安全留白后无法容纳等比原画')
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
  const scaled = resizeRgbaBilinear(source.rgba, source.width, source.height, width, height)
  // Bilinear sampling can expand the visible contour or erase a tiny subject.
  const visible = scaled === source.rgba ? box : alphaBounds(scaled, width)
  if (
    left + visible.left < spec.margin ||
    top + visible.top < spec.margin ||
    left + visible.left + visible.width > w - spec.margin ||
    top + visible.top + visible.height > h - spec.margin
  )
    throw new Error('原画缩放后侵入安全留白')
  const transform = { left, top, width, height }
  if (scaled === source.rgba && width === w && height === h && left === 0 && top === 0)
    return { shifted: false, image: source, transform }

  // Use the whole frame: even a faint sample outside the measured bounds
  // belongs to the original. Offset-only registration preserves hidden RGB too.
  const rgba = new Uint8Array(w * h * 4)
  for (let y = 0; y < height; y++) {
    const start = y * width * 4
    rgba.set(scaled.subarray(start, start + width * 4), ((top + y) * w + left) * 4)
  }
  return { shifted: true, image: { width: w, height: h, rgba }, transform }
}
