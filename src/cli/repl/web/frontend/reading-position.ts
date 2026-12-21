// This is strictly a text scroll anchor. Within a long paragraph, measure progress
// as a fraction so wrapping and font changes keep the reader nearby.
export type TextPosition = {
  turn: number
  page: string | undefined
  offset: number
  end: boolean
  scroll: number
}

function firstVisible(nodes: HTMLCollectionOf<Element>, top: number) {
  if (!nodes.length) return null
  let low = 0, high = nodes.length
  while (low < high) {
    const mid = Math.floor((low + high) / 2)
    if (nodes[mid].getBoundingClientRect().bottom <= top) low = mid + 1
    else high = mid
  }
  return nodes.item(Math.min(low, nodes.length - 1)) as HTMLElement | null
}

export function textPosition(story: HTMLElement): TextPosition | undefined {
  const top = story.getBoundingClientRect().top
  // Ignore a sliver of the preceding turn above the first readable heading.
  const section = firstVisible(story.getElementsByClassName('story-turn'), top + Math.min(36, story.clientHeight / 5))
  if (!section) return
  const line = firstVisible(section.getElementsByTagName('p'), top)
  const rect = (line ?? section).getBoundingClientRect()
  const delta = top - rect.top
  return {
    turn: Number(section.dataset.turn),
    page: line?.dataset.storyPage,
    offset: delta > 0 && rect.height ? delta / rect.height : delta,
    end: story.scrollHeight - story.clientHeight - story.scrollTop <= 2,
    scroll: story.scrollTop,
  }
}

export type Destination = TextPosition | {turn: number}

export function positionText(story: HTMLElement, target: Destination) {
  if ('end' in target && target.end) {
    story.scrollTop = story.scrollHeight
    return
  }
  const paragraph = 'page' in target && target.page ? story.ownerDocument.getElementById('story-' + target.page) : null
  const element = paragraph ?? story.ownerDocument.getElementById('turn-' + target.turn)
  if (!element || (!paragraph && target.turn === 0)) {
    story.scrollTop = 0
    return
  }
  const rect = element.getBoundingClientRect()
  const offset = 'offset' in target ? target.offset : -12
  story.scrollTop += rect.top - story.getBoundingClientRect().top + (offset > 0 ? offset * rect.height : offset)
}
