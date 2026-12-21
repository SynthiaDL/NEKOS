import { createSignal } from 'solid-js'

// UI preferences only. Never put story text, tokens or drafts in this store.
const memory = new Map<string, string>()
const [temporaryPreferences, markTemporary] = createSignal(false)
export { temporaryPreferences }

export function readPreference(key: string): string | null {
  if (memory.has(key)) return memory.get(key)!
  try { return localStorage.getItem(key) }
  catch { markTemporary(true); return null }
}

export function writePreference(key: string, value: string): void {
  memory.set(key, value)
  try { localStorage.setItem(key, value) }
  catch { markTemporary(true) }
}
