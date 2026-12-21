// On failure or cancellation, stop dispatching and drain started jobs.
export async function drainQueue<T>(
  ready: readonly T[],
  limit: number,
  run: (item: T, index: number) => Promise<void>,
  signal?: AbortSignal,
) {
  if (!Number.isSafeInteger(limit) || limit < 1) throw new RangeError('concurrency 必须是正整数')
  const active = new Set<Promise<void>>()
  const errors: unknown[] = []
  let cursor = 0
  do {
    while (cursor < ready.length && active.size < limit && !signal?.aborted && !errors.length) {
      const index = cursor++
      const job = run(ready[index], index)
        .catch(error => { errors.push(error) })
        .finally(() => { active.delete(job) })
      active.add(job)
    }
    if (!active.size) break
    await Promise.race(active)
  } while (active.size || cursor < ready.length)
  signal?.throwIfAborted()
  return errors
}

export async function parallel<T, R>(
  items: readonly T[],
  limit: number,
  action: (item: T, index: number) => Promise<R>,
  options: { signal?: AbortSignal } = {},
): Promise<R[]> {
  const results: R[] = []
  const errors = await drainQueue(items, limit, async (item, i) => {
    results[i] = await action(item, i)
  }, options.signal)
  if (errors.length) throw errors[0]
  return results
}
