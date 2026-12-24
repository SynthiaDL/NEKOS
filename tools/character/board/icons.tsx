const paths = {
  pencil: 'M4 16 16 4a2.8 2.8 0 0 1 4 4L8 20l-5 1 1-5ZM14 6l4 4',
  trash: 'M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7',
  brush: 'M9 14l9-11a2 2 0 0 1 3 3l-11 10M5 21H2c3-2 1-8 6-8a4 4 0 0 1 3 5c-1 2-3 3-6 3Z',
  pin: 'M12 22s7-7 7-13a7 7 0 1 0-14 0c0 6 7 13 7 13ZM14.5 9a2.5 2.5 0 1 1-5 0a2.5 2.5 0 1 1 5 0',
  frame: 'M8 4H4v4M4 16v4h4m8 0h4v-4M20 8V4h-4M9 9h6v6H9z',
  rect: 'M9 4h2m3 0h2m2 0a2 2 0 0 1 2 2M4 9v2m0 3v2m0 2a2 2 0 0 0 2 2m3 0h2m3 0h2m2 0a2 2 0 0 0 2-2m0-3v-2m0-3V8M4 6a2 2 0 0 1 2-2',
  hand: 'M8 12V5a1.5 1.5 0 0 1 3 0v6-8a1.5 1.5 0 0 1 3 0v8-6a1.5 1.5 0 0 1 3 0v7-4a1.5 1.5 0 0 1 3 0v7c0 9-10 9-13 4l-4-6a1.8 1.8 0 0 1 3-2l2 2',
  plus: 'M5 12h14M12 5v14', minus: 'M5 12h14', close: 'M6 6l12 12M6 18 18 6',
  layers: 'm3 7 9-4 9 4-9 4zM3 12l9 4 9-4M3 17l9 4 9-4',
  photo: 'M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2M3 17l5-5 4 4 4-6 5 6M10 9a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0',
  pair: 'M3 4h7v16H3zM14 4h7v16h-7z',
  desktop: 'M4 4h16a1 1 0 0 1 1 1v11H3V5a1 1 0 0 1 1-1M12 16v4M8 20h8',
  mobile: 'M4 6h16q2 0 2 2v8q0 2-2 2H4q-2 0-2-2V8q0-2 2-2M18 11v2',
  chat: 'M20 14a3 3 0 0 1-3 3H9l-5 4V7a3 3 0 0 1 3-3h10a3 3 0 0 1 3 3zM8 9h8M8 12h5',
  sparkle: 'M10 4c1 6 2 7 8 8-6 1-7 2-8 8-1-6-2-7-8-8 6-1 7-2 8-8ZM19 2v6m-3-3h6',
  copy: 'M8 8h12v13H8zM4 16H3V3h12v1',
  send: 'm3 4 18 8-18 8 3-8-3-8Zm3 8h15',
  eye: 'M2 12Q12-3 22 12 12 27 2 12M15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
  hidden: 'M3 3l18 18M6 7l-4 5q5 8 14 6M10 5q7-1 12 7l-3 4',
  help: 'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M9 9a3 3 0 1 1 5 2l-2 2v1m0 3h.01',
  left: 'M15 5l-7 7 7 7', right: 'M9 5l7 7-7 7',
  target: 'M20 12a8 8 0 1 1-16 0 8 8 0 1 1 16 0M2 12h4m12 0h4M12 2v4m0 12v4m0-10h.01',
  check: 'm5 12 5 5L20 6', sidebar: 'M3 4h18v16H3zM9 4v16',
}
export type Glyph = keyof typeof paths
export function Icon(props: { name: Glyph; size?: number }) {
  return <svg aria-hidden="true" width={props.size ?? 18} height={props.size ?? 18} viewBox="0 0 24 24" fill="none"
    stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8">
    <path d={paths[props.name]}/>
  </svg>
}

export function Logo() {
  return <svg width="32" height="32" viewBox="0 0 36 36" aria-hidden="true">
    <path fill="currentColor" d="M3 5Q4 1 8 4L15 9Q18 8 21 9L28 4Q32 1 33 5L34 20C34 36 2 36 2 20Z"/>
    <path stroke="white" stroke-width="3.2" stroke-linecap="round" d="M11.5 17v4m13-4v4"/>
    <path stroke="white" stroke-width="1.7" stroke-linecap="round" fill="none" d="M15 23q3 3 6 0"/>
  </svg>
}
