import { createEffect, createSignal, onSettled } from 'solid-js'

// UI preferences only. Never put story text, tokens or drafts in this store.
const memory = new Map<string, string>()
const [temporaryPreferences, markTemporary] = createSignal(false)
export { temporaryPreferences }

export function readPreference(key: string): string | null {
  if (memory.has(key)) return memory.get(key)!
  try { return localStorage.getItem(key) }
  catch {
    // Reads also run during component initialization, outside the write phase.
    queueMicrotask(() => markTemporary(true))
    return null
  }
}

export function writePreference(key: string, value: string): void {
  memory.set(key, value)
  try { localStorage.setItem(key, value) }
  catch { markTemporary(true) }
}

export const FONT_SIZES = ['16', '18', '20', '22', '24'] as const
export const COLOR_THEMES = { auto: '跟随系统', light: '浅色', dark: '深色' } as const
export type FontSize = (typeof FONT_SIZES)[number]
export type ColorTheme = keyof typeof COLOR_THEMES

const isFontSize = (value: string | null): value is FontSize =>
  value !== null && (FONT_SIZES as readonly string[]).includes(value)
const isColorTheme = (value: string | null): value is ColorTheme =>
  value !== null && Object.hasOwn(COLOR_THEMES, value)

const initialSize = typeof window === 'undefined' ? null : readPreference('size')
const initialTheme = typeof window === 'undefined' ? null : readPreference('theme')
const [fontSize, setFontSizeSignal] = createSignal<FontSize>(isFontSize(initialSize) ? initialSize : '18')
const [colorTheme, setColorThemeSignal] = createSignal<ColorTheme>(isColorTheme(initialTheme) ? initialTheme : 'auto')

export { fontSize, colorTheme }

export function setFontSize(value: string): void {
  if (!isFontSize(value)) return
  setFontSizeSignal(value)
  writePreference('size', value)
}

export function setColorTheme(value: string): void {
  if (!isColorTheme(value)) return
  setColorThemeSignal(value)
  writePreference('theme', value)
}

export function bindDisplay(): void {
  const root = document.documentElement.style
  const syncColor = () => {
    const meta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]')
    if (meta) meta.content = getComputedStyle(document.body).backgroundColor
  }
  createEffect(fontSize, value => { root.setProperty('--size', value + 'px') })
  createEffect(colorTheme, value => {
    root.colorScheme = value === 'auto' ? 'light dark' : value
    syncColor()
  })
  onSettled(() => {
    const dark = matchMedia('(prefers-color-scheme: dark)')
    dark.addEventListener('change', syncColor)
    return () => dark.removeEventListener('change', syncColor)
  })
}
