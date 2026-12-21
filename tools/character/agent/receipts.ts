import fs from 'node:fs'
import path from 'node:path'
import { sameFile } from '../shared/files.ts'

// Each attempt and each isolated workspace owns fresh, anonymous input copies.
export function evidenceCopies(images: string[], folder: string) {
  const copies = images.map((_, i) => path.join(folder, 'sample-' + (i + 1) + '.png'))
  const matches = () => images.every((image, i) => sameFile(image, copies[i]))
  function prepare() {
    images.forEach((image, i) => fs.copyFileSync(image, copies[i], fs.constants.COPYFILE_EXCL))
    if (!matches()) throw new Error('复制期间画面变化')
  }
  return { matches, prepare, copies }
}
