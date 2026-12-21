import fs from 'node:fs'

const signature = Buffer.from('gimp xcf ')

export function checkXcfHeader(file: string, field: string) {
  const fd = fs.openSync(file, 'r')
  try {
    const header = Buffer.alloc(signature.length)
    if (fs.readSync(fd, header) !== header.length || !header.equals(signature))
      throw new Error(field + '无效')
  } finally {
    fs.closeSync(fd)
  }
}
