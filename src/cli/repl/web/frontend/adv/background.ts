// Public image IDs only. Private locations and the neutral sentinel never
// appear as files in a packaged background catalog.
export function catalogId(id: unknown): id is string {
  return typeof id === 'string' && /^[a-z][a-z0-9-]{0,127}$/.test(id) &&
    id !== 'unlisted' && !id.startsWith('local-')
}
