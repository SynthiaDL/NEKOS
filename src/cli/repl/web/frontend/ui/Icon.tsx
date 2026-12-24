const icons = {
  menu: 'M4 6h16M4 12h16M4 18h16',
  replay: 'M4 4v6h6M4 10a8 8 0 1 1 1 7',
  play: 'M6 4l13 8-13 8z',
  pause: 'M8 5v14M16 5v14',
  hide: 'M2 12c5-9 15-9 20 0-5 9-15 9-20 0zM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0',
  history: 'M4 5h16v14H4z M8 9h8 M8 13h5',
  rotate: 'M4 6h16v12H4z M17 11v2 M9 3h5l-2-2 M15 21h-5l2 2',
  close: 'M6 6l12 12M6 18 18 6',
  back: 'M15 5l-7 7 7 7',
  saves: 'M4 5a2 2 0 0 1 2-2h12v18H6a2 2 0 0 1-2-2V5ZM4 17h14M9 3v8l2.5-2 2.5 2V3',
  player: 'M16.5 8a4.5 4.5 0 1 1-9 0 4.5 4.5 0 0 1 9 0ZM4 21c0-4 3-6 8-6s8 2 8 6',
  settings: 'M3 7h4m5 0h9M3 17h9m5 0h4M12 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Zm5 10a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Z',
  guide: 'M21 12A9 9 0 1 1 3 12a9 9 0 0 1 18 0ZM9 9a3 3 0 1 1 4.3 2.7C12 12.3 12 13 12 14m0 3v.1',
  debug: 'm7 7-5 5 5 5M17 7l5 5-5 5m-3-13-4 16',
  edit: 'M4 20l4-1L20 7l-3-3L5 16z M14 7l3 3',
  collapse: 'M5 9l7 7 7-7',
  forward: 'M4 12h16m-7-7 7 7-7 7',
  send: 'M12 20V4m-7 7 7-7 7 7'
}
export type IconName = keyof typeof icons
export function Icon(props: {name: IconName}) {
  return <svg viewBox="0 0 24 24" aria-hidden="true" width="20" height="20" fill="none"
    stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
    <path d={icons[props.name]}/>
  </svg>
}
