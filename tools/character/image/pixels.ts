export interface RgbaImage {
  width: number
  height: number
  rgba: Uint8Array
}

// For visual comparisons RGB is immaterial at zero alpha. Edit permissions
// and change bounds below must still account for all four original channels.
export function pixelsEqual(a: RgbaImage, b: RgbaImage) {
  if (a.width !== b.width || a.height !== b.height) return false
  for (let i = 0; i < a.rgba.length; i += 4) {
    if (a.rgba[i + 3] === 0 && b.rgba[i + 3] === 0) continue
    if (!samePixel(a.rgba, b.rgba, i)) return false
  }
  return true
}

function samePixel(a: Uint8Array, b: Uint8Array, i: number) {
  return a[i] === b[i] && a[i + 1] === b[i + 1] && a[i + 2] === b[i + 2] && a[i + 3] === b[i + 3]
}

export function checkPixels(id: string, original: RgbaImage, candidate: RgbaImage, allowed: Uint8Array) {
  const size = original.width * original.height
  if (
    candidate.width !== original.width ||
    candidate.height !== original.height ||
    original.rgba.length !== 4 * size ||
    candidate.rgba.length !== 4 * size ||
    allowed.length !== size
  )
    throw new Error('像素尺寸不一致 ' + id)
  let changed = 0
  for (let i = 0; i < size; i++) {
    if (samePixel(original.rgba, candidate.rgba, i * 4)) continue
    if (allowed[i] !== 255) throw new Error('保护区或授权范围外发生修改 ' + id + ' pixel=' + i)
    changed++
  }
  return changed
}

export function frameDelta(a: RgbaImage, b: RgbaImage) {
  if (a.width !== b.width || a.height !== b.height) throw new Error('跨轮审片尺寸不一致')
  let left = a.width,
    right = -1,
    top = a.height,
    bottom = -1,
    changed = 0
  for (let i = 0; i < a.rgba.length; i += 4) {
    if (samePixel(a.rgba, b.rgba, i)) continue
    const x = (i / 4) % a.width,
      y = Math.floor(i / 4 / a.width)
    left = Math.min(left, x)
    right = Math.max(right, x)
    top = Math.min(top, y)
    bottom = Math.max(bottom, y)
    changed++
  }
  return { width: a.width, height: a.height, changed, bounds: changed ? { left, top, right, bottom } : null }
}

export function resizeRgbaBilinear(src: Uint8Array, sw: number, sh: number, dw: number, dh: number) {
  if (sw === dw && sh === dh) return src
  const out = new Uint8Array(dw * dh * 4)
  for (let y = 0; y < dh; y++) {
    const fy = ((y + 0.5) * sh) / dh - 0.5
    const y0 = Math.max(0, Math.min(sh - 1, Math.floor(fy)))
    const y1 = Math.max(0, Math.min(sh - 1, y0 + 1))
    const ty = Math.max(0, Math.min(1, fy - y0))
    for (let x = 0; x < dw; x++) {
      const fx = ((x + 0.5) * sw) / dw - 0.5
      const x0 = Math.max(0, Math.min(sw - 1, Math.floor(fx)))
      const x1 = Math.max(0, Math.min(sw - 1, x0 + 1))
      const tx = Math.max(0, Math.min(1, fx - x0))
      const i00 = (y0 * sw + x0) * 4
      const i10 = (y0 * sw + x1) * 4
      const i01 = (y1 * sw + x0) * 4
      const i11 = (y1 * sw + x1) * 4
      const a00 = src[i00 + 3] / 255,
        a10 = src[i10 + 3] / 255
      const a01 = src[i01 + 3] / 255,
        a11 = src[i11 + 3] / 255
      const w00 = (1 - tx) * (1 - ty),
        w10 = tx * (1 - ty)
      const w01 = (1 - tx) * ty,
        w11 = tx * ty
      const outA = a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11
      const di = (y * dw + x) * 4
      if (outA > 1e-4) {
        out[di] = Math.round(
          (src[i00] * a00 * w00 + src[i10] * a10 * w10 + src[i01] * a01 * w01 + src[i11] * a11 * w11) / outA,
        )
        out[di + 1] = Math.round(
          (src[i00 + 1] * a00 * w00 +
            src[i10 + 1] * a10 * w10 +
            src[i01 + 1] * a01 * w01 +
            src[i11 + 1] * a11 * w11) /
            outA,
        )
        out[di + 2] = Math.round(
          (src[i00 + 2] * a00 * w00 +
            src[i10 + 2] * a10 * w10 +
            src[i01 + 2] * a01 * w01 +
            src[i11 + 2] * a11 * w11) /
            outA,
        )
        out[di + 3] = Math.round(outA * 255)
      }
    }
  }
  return out
}

// The visitor receives a temporary view of the queue for one component.
export function connectedComponents(
  binaryMask: Uint8Array,
  width: number,
  height: number,
  visit: (points: Int32Array) => void,
) {
  const total = width * height
  const visited = new Uint8Array(total)
  const queue = new Int32Array(total)
  for (let i = 0; i < total; i++) {
    if (!binaryMask[i] || visited[i]) continue
    let head = 0
    let tail = 0
    queue[tail++] = i
    visited[i] = 1
    while (head < tail) {
      const cur = queue[head++]
      const cx = cur % width
      const cy = (cur - cx) / width
      if (cx > 0 && binaryMask[cur - 1] && !visited[cur - 1]) {
        visited[cur - 1] = 1
        queue[tail++] = cur - 1
      }
      if (cx + 1 < width && binaryMask[cur + 1] && !visited[cur + 1]) {
        visited[cur + 1] = 1
        queue[tail++] = cur + 1
      }
      if (cy > 0 && binaryMask[cur - width] && !visited[cur - width]) {
        visited[cur - width] = 1
        queue[tail++] = cur - width
      }
      if (cy + 1 < height && binaryMask[cur + width] && !visited[cur + width]) {
        visited[cur + width] = 1
        queue[tail++] = cur + width
      }
    }
    visit(queue.subarray(0, tail))
  }
}
