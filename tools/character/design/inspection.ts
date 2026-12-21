import type { ActorSpec } from '../contracts/spec.ts'

// Keep one common reference for the set and one per outfit. An additional
// row compares the same pose across outfits when no group already covers it.
export function inspectionGroups(spec: ActorSpec) {
  const { cells } = spec
  const primary = cells.find((cell) => cell.id === spec.primary)!
  const groups: (typeof cells)[] = []
  for (const outfit of new Set(cells.map((cell) => cell.outfit.id))) {
    const items = cells.filter((cell) => cell.outfit.id === outfit)
    for (let i = 0; i < items.length; i += 4)
      groups.push([...new Set([primary, items[0], ...items.slice(i, i + 4)])])
  }
  for (const pose of new Set(cells.map((cell) => cell.pose.id))) {
    const row = cells.filter((cell) => cell.pose.id === pose)
    if (row.length < 2 || groups.some((group) => row.every((cell) => group.includes(cell)))) continue
    for (let i = 1; i < row.length; i += 4) groups.push([row[0], ...row.slice(i, i + 4)])
  }
  return groups.map((group) =>
    group.map(({ id, pose, outfit }) => ({ id, pose: pose.brief, outfit: outfit.brief })),
  )
}
