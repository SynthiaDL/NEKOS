import { createSignal } from 'solid-js'
import type { Snapshot } from './protocol/boundary.ts'

export type Edit = { text: string }
export type SubmittedEdits = { draft?: Edit; hint?: Edit }
export type RetryDraft = { origin: string; edits: SubmittedEdits }
type DraftOwner = Pick<NonNullable<Snapshot['session']>, 'id' | 'player'>

// Two commands, edits or receipt operations can run before Solid's next
// microtask. Update the client's admission checks and edit identities
// synchronously. Solid batches the notification to their UI readers.
export function createSyncSlot<T>(initial: T) {
  let current = initial
  const [track, notify] = createSignal(undefined, { equals: false })
  return [
    () => { track(); return current },
    (value: T) => {
      if (value === current) return
      current = value
      notify()
    }
  ] as const
}

// The editor keeps the same edit across save changes. Re-typing the same
// words after changing them creates a new edit, protected from late receipts.
export function createDraftEditor(scope: 'session' | 'player') {
  const [entry, setEntry] = createSyncSlot<Edit | undefined>(undefined)
  const stored = new Map<string, { edit: Edit; player: DraftOwner['player'] }>()
  const read = () => entry()?.text ?? ''
  return {
    read,
    write(text: string) {
      if (text !== read()) setEntry(text ? { text } : undefined)
    },
    capture: (text?: string) => text === read() ? entry() : undefined,
    dirty: () => !!read().trim() || stored.size > 0,
    switchTo(previous: DraftOwner | null | undefined, next: DraftOwner | null) {
      const current = entry()
      if (previous && current?.text.trim()) stored.set(previous.id, { edit: current, player: previous.player })
      const saved = next && stored.get(next.id)
      if (next) stored.delete(next.id)
      setEntry(saved && (scope === 'session' || saved.player === next.player) ? saved.edit : undefined)
    },
    complete(edit: Edit | undefined, source?: string) {
      if (!edit) return
      if (entry() === edit) setEntry(undefined)
      else if (source && stored.get(source)?.edit === edit) stored.delete(source)
    },
    clear() {
      stored.clear()
      setEntry(undefined)
    }
  }
}
