import { installPortraits } from '../adv/portraits.ts'

export async function loadContent() {
  const response = await fetch('/content.json', { cache: 'no-store', mode: 'same-origin' })
  if (!response.ok) throw Error('无法读取作品信息')
  const { portraits: layout, notice, idleBottom: bottom } = await response.json()
  if (typeof notice !== 'string' || !notice.trim()) throw Error('缺少作品说明')
  installPortraits(layout, bottom)
  // The standalone preview has no paired state endpoint.
  return { notice, host: response.headers.get('X-NEKOS-Host') }
}
