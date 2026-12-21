import { indexOriginals } from '../agent/ask.ts'
import { resolveSafeRelativePath } from '../contracts/manifest-boundary.ts'
import type { DesignRound } from './types.ts'

// Select by the original observation's role, including non-representative
// members of merged roots. A prose description cannot enlarge this scope.
export function requiresScreens(goals: DesignRound['requirements'], cell: string) {
  return [...goals.open, ...goals.preserve].some((root) =>
    root.checks.some((c) => c.trigger === cell && c.observations.some((o) => screenRole(o.source))),
  )
}

export function screenRole(source: string) {
  return source === 'micro_game' || source === 'macro_pick'
}

export function shortViews(dir: string, cell: string) {
  return [0, 2].map((i) =>
    resolveSafeRelativePath(dir, 'views/' + cell + '/' + i + '.png', '实机复核', {
      allowedExtensions: ['.png'],
    }).absolute,
  )
}

// Keep the original slots first so that a repeated screenshot can never be
// mistaken for the original used to check an unchanged candidate.
export function designEvidence(dirs: [string, string, string], cell: string, screens: boolean) {
  const art = dirs.map((dir) =>
    resolveSafeRelativePath(dir, 'originals/' + cell + '.png', '原画复核', { allowedExtensions: ['.png'] }).absolute,
  )
  const indexed = indexOriginals(screens ? [...art, ...dirs.flatMap((dir) => shortViews(dir, cell))] : art)
  const [first, last, current, a, b, c, d, e, f] = indexed.slots
  return {
    ...indexed,
    first, last, current,
    screens: screens ? {
      first: { desktopShort: a, mobileShort: b },
      last: { desktopShort: c, mobileShort: d },
      current: { desktopShort: e, mobileShort: f },
    } : undefined,
  }
}
