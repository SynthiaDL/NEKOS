import type { JSX } from '@solidjs/web'
import './tokens.css'

export type ReaderTheme = 'text' | 'adv'

type Props = {
  theme: ReaderTheme
  scheme?: 'light' | 'dark'
  class?: JSX.ClassValue
  children: JSX.Element
}

export function Theme(props: Props) {
  return <div class={props.class} data-theme={props.theme} data-scheme={props.scheme}>
    {props.children}
  </div>
}
