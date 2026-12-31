// Match the command parser's shell quoting, including embedded apostrophes.
export function quote(value: string) {
  return "'" + value.replaceAll("'", "'\\''") + "'"
}

export const commands = {
  continueTurn: () => ':continue',
  retry: () => ':retry',
  advRetry: (turn: number) => ':adv-retry ' + turn,
  options: (hint?: string) => hint?.trim() ? ':options -- ' + quote(hint) : ':options',
  choose: (number: number, edit = false) => (edit ? ':choose --edit ' : ':choose ') + number,
  list: (target: 'session' | 'scene') => ':' + target + ' list',
  loadSession: (id: string) => ':session load -- ' + quote(id),
  newSession: (sceneId?: string) => sceneId ? ':session new -- ' + quote(sceneId) : ':session new',
  fork: (turn: number) => ':fork ' + quote('#' + turn),
  switchPlayer: (name: string) => ':player -- ' + quote(name),
  debug: (view: string) => ':debug ' + view,
  help: () => ':help',
}
