// Public image IDs only. Private locations and the neutral sentinel never
// appear as files in a packaged background catalog.
export function catalogId(id: unknown): id is string {
  return typeof id === 'string' && /^[a-z][a-z0-9-]{0,127}$/.test(id) &&
    id !== 'unlisted' && !id.startsWith('local-')
}

const transitions = ['gradual', 'light', 'cut', 'door', 'travel', 'skip'] as const
export type Transition = typeof transitions[number]

// undefined means the previous page belongs to a different history window.
// A known neutral frame (null) cannot participate in a transition.
export function matchesTransition(value: unknown, from: string | null | undefined, to: string | null):
  value is Transition | null {
  return value === null || (from !== null && to !== null &&
    (value === 'skip' || (from !== to && transitions.some(kind => kind === value))))
}
