import { crc32 } from 'node:zlib'
import { ColorType, PNG, readHeader } from '@jimp/pngjs'
import type { RgbaImage } from './pixels.ts'

interface DecodedPng extends RgbaImage {
  bitDepth: number
  colorType: number
}

function preflight(buf: Buffer) {
  let header
  try {
    header = readHeader(buf)
  } catch (cause) {
    throw new Error('PNG 文件头无效 · ' + String(cause), { cause })
  }
  const { width, height, depth: bitDepth, colorType, interlace } = header
  if (buf.readUInt32BE(8) !== 13) throw new Error('PNG 首块必须为完整 IHDR')
  if (width > 16384 || height > 16384)
    throw new Error(`PNG 尺寸超出支持范围: ${width}x${height}`)
  if (interlace) throw new Error('不支持交错 (Adam7) PNG')

  let sawIdat = false
  let paletteEntries = 0
  let sawTransparency = false
  for (let offset = 8; offset < buf.length;) {
    if (offset + 12 > buf.length) throw new Error('PNG 块头截断')
    const length = buf.readUInt32BE(offset)
    const type = buf.toString('latin1', offset + 4, offset + 8)
    const end = offset + 8 + length
    if (end + 4 > buf.length) throw new Error(`PNG 块 ${type} 数据截断`)
    // The decoder can skip damaged metadata. Require a valid CRC on every chunk.
    if (crc32(buf.subarray(offset + 4, end)) !== buf.readUInt32BE(end))
      throw new Error(`PNG 块 ${type} CRC 校验失败`)

    if (type === 'IHDR' && offset !== 8) throw new Error('PNG IHDR 块重复')
    if (type === 'PLTE') {
      if (paletteEntries || sawIdat || !length || length > 768 || length % 3 !== 0)
        throw new Error('PNG PLTE 块无效')
      paletteEntries = length / 3
    } else if (type === 'tRNS') {
      const validKey =
        (colorType === ColorType.GRAYSCALE && length === 2) ||
        (colorType === ColorType.COLOR && length === 6) ||
        (colorType === ColorType.PALETTE && paletteEntries > 0 && length <= paletteEntries)
      if (sawTransparency || sawIdat || !validKey) throw new Error('PNG tRNS 块无效')
      sawTransparency = true
    } else if (type === 'IDAT') {
      sawIdat = true
    } else if (type === 'IEND') {
      if (length || end + 4 !== buf.length) throw new Error('PNG IEND 或文件尾无效')
      if (!sawIdat) throw new Error('PNG 缺少 IDAT')
      if (colorType === ColorType.PALETTE && !paletteEntries) throw new Error('索引色 PNG 缺少 PLTE 调色板')
      return { width, height, bitDepth, colorType }
    }
    offset = end + 4
  }
  throw new Error('PNG 缺少 IEND')
}

export function decodePng(buffer: Uint8Array): DecodedPng {
  const bytes = Buffer.isBuffer(buffer) ? buffer : Buffer.from(buffer)
  const { width, height, bitDepth, colorType } = preflight(bytes)
  // The synchronous decoder requires complete rows but ignores excess scanline data.
  const indexed = colorType === ColorType.PALETTE
  const { data, palette } = PNG.sync.read(bytes, { keepIndexed: indexed, skipRescale: bitDepth === 16 })
  if (data.length !== width * height * (indexed ? 1 : 4) || data.BYTES_PER_ELEMENT !== (bitDepth === 16 ? 2 : 1))
    throw new Error('PNG 解码结果与声明的尺寸或位深不匹配')
  let rgba: Uint8Array
  if (indexed) {
    // Reject invalid indices instead of substituting the decoder's default black.
    if (!palette) throw new Error('索引色 PNG 缺少 PLTE 调色板')
    rgba = new Uint8Array(width * height * 4)
    for (let i = 0; i < data.length; i++) {
      const color = palette[data[i]]
      if (!color) throw new Error('PNG 调色板索引越界')
      rgba.set(color, 4 * i)
    }
  } else if (bitDepth === 16) {
    rgba = new Uint8Array(data.length)
    for (let i = 0; i < data.length; i++) rgba[i] = data[i] >>> 8
  } else {
    rgba = new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
  }

  return { width, height, bitDepth, colorType, rgba }
}

export function encodePng(width: number, height: number, rgba: Uint8Array) {
  if (!Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0)
    throw new Error(`无效的 PNG 编码尺寸: ${width}x${height}`)
  if (rgba.length !== width * height * 4)
    throw new Error(`RGBA 缓冲区长度不匹配: 期望 ${width * height * 4}, 实际 ${rgba.length}`)
  // Comparison crops are regenerated and checked byte-for-byte on resume.
  return PNG.sync.write(
    { width, height, data: rgba },
    { bitDepth: 8, colorType: ColorType.COLOR_ALPHA, filterType: 0, deflateLevel: 6, deflateStrategy: 0 },
  )
}

// Both inputs have passed preflight or were written by encodePng. Keep the
// export's color profile, resolution and other ancillary chunks byte for byte.
function dataSpan(bytes:Buffer) {
  let start=8
  while(bytes.toString('latin1',start+4,start+8)!=='IDAT')start+=12+bytes.readUInt32BE(start)
  let end=start
  while(bytes.toString('latin1',end+4,end+8)==='IDAT')end+=12+bytes.readUInt32BE(end)
  return {start,end}
}

export function restoreClearedRgb(base:DecodedPng, exported:Buffer) {
  const frame=decodePng(exported)
  // In RGBA8 comparisons a nonzero 16-bit alpha can round down to zero.
  // Never infer transparency from such a projection or reduce the bit depth.
  if(base.bitDepth===16||frame.bitDepth!==8||frame.colorType!==ColorType.COLOR_ALPHA||
    frame.width!==base.width||frame.height!==base.height)return exported
  const a=base.rgba,b=frame.rgba
  let changed=false
  for(let i=0;i<b.length;i+=4){
    if(a[i+3]||b[i+3]||b[i]||b[i+1]||b[i+2]||!(a[i]||a[i+1]||a[i+2]))continue
    b[i]=a[i]
    b[i+1]=a[i+1]
    b[i+2]=a[i+2]
    changed=true
  }
  if(!changed)return exported
  const encoded=encodePng(frame.width,frame.height,b)
  const original=dataSpan(exported),replacement=dataSpan(encoded)
  return Buffer.concat([exported.subarray(0,original.start),encoded.subarray(replacement.start,replacement.end),
    exported.subarray(original.end)])
}
