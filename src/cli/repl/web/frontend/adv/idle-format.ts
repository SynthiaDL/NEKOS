// Match Rust str::chars, including astral characters and excluding lone surrogates.
export function isTimelineName(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0 && value.trim() === value &&
    Array.from(value).length <= 128 && !/[\p{Cc}\p{Cs}]/u.test(value)
}
