import fs from 'node:fs'

export interface ReviewPage {
  name: string
  cells: { id: string; label: string }[]
  sets: { id: string; base: string }[]
  ticket: string
  recommended: string
  maxJobs: number
  outcome: {
    from: string
    edits: { cell: string; goal: string; allowed: unknown[] }[]
    results: { id: string; eligible: boolean; reason: string }[]
  } | null
}

// Embed local assets so a review can be opened from disk without a server.
export function renderReview(data: ReviewPage) {
  const asset = (name: string) => fs.readFileSync(new URL(name, import.meta.url), 'utf8')
  return asset('./index.html')
    .replace('__REVIEW_STYLE__', () => asset('./review.css'))
    .replace('__REVIEW_SCRIPT__', () => asset('./review.js'))
    .replace('__REVIEW_DATA__', () => JSON.stringify(data).replaceAll('<', '\\u003c'))
}
