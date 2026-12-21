import { encodePng } from '../image/png.ts'

export function fillSolidRgba(width: number, height: number, [r, g, b, a = 255]: readonly number[]) {
  const out = new Uint8Array(width * height * 4)
  const color = [r, g, b, a]
  for (let i = 0; i < out.length; i += 4) out.set(color, i)
  return out
}

export function makeRectPng(
  w: number,
  h: number,
  rect: [number, number, number, number],
  color = [60, 120, 180, 255],
  bg = [0, 0, 0, 0],
) {
  const rgba = fillSolidRgba(w, h, bg)
  const [x0, y0, x1, y1] = rect
  for (let y = y0; y < y1; y++) {
    for (let x = x0; x < x1; x++) {
      const i = (y * w + x) * 4
      rgba[i] = color[0]
      rgba[i + 1] = color[1]
      rgba[i + 2] = color[2]
      rgba[i + 3] = color[3]
    }
  }
  return { rgba, buf: encodePng(w, h, rgba) }
}
