import { onSettled } from 'solid-js'
import type { JSX } from '@solidjs/web'
import styles from './ScrollArea.module.css'

// Native scrolling and a visual overflow hint. Only the owner knows whether a
// new view opens at the first action or at the most recent history entry.
export function createScrollArea() {
  let area!: HTMLDivElement
  let content!: HTMLDivElement

  function measure() {
    area.toggleAttribute('data-more', area.scrollHeight - area.scrollTop > area.clientHeight + 1)
  }

  function reset(position: 'start' | 'end') {
    area.scrollTop = position === 'end' ? area.scrollHeight : 0
    measure()
  }

  function View(props: {class?: string; children: JSX.Element}) {
    onSettled(() => {
      // The viewport can stay the same size while an async query adds rows.
      const observer = new ResizeObserver(measure)
      observer.observe(area)
      observer.observe(content)
      return () => observer.disconnect()
    })
    return <div ref={area} class={[styles.area, props.class]} data-scroll-area="" onScroll={measure}>
      <div ref={content} class={styles.content}>{props.children}</div>
    </div>
  }
  return { View, reset, element: () => area }
}
