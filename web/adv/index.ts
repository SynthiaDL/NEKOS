import { loadContent } from '../protocol/catalog.ts'
import { mountAdv } from './view.tsx'

const root = document.getElementById('adv')!
try {
  await loadContent()
  const response = await fetch('./story.json', { cache: 'no-store', mode: 'same-origin' })
  if (!response.ok) throw new Error('故事载入失败')
  const story = await response.json()
  mountAdv(root, story)
  document.title = story.title + ' · NEKOS'
  root.focus({ preventScroll: true })
} catch {
  const alert = document.createElement('p')
  alert.setAttribute('role', 'alert')
  alert.textContent = '无法读取故事。请检查服务中的 story.json 后刷新页面。'
  root.replaceChildren(alert)
}
