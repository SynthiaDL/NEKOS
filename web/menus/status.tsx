import type { createClient } from '../client.ts'
import { StatusBar } from '../ui/StatusBar.tsx'
import type { ReaderTheme } from '../ui/Theme.tsx'

type Client = ReturnType<typeof createClient>

export function Status(props: { client: Client; modal: boolean; theme?: ReaderTheme }) {
  const c = props.client
  const reconnect = () => !c.online() || c.confirming()
  const phase = () => !c.active() ? undefined : !c.online() ? '连接中断，主机可能仍在生成' :
    c.cancelling() ? '正在取消，等待最终结果' : c.active()?.phase
  return <StatusBar modal={props.modal} theme={props.theme} notice={c.state() ? c.notice() : undefined} kind={c.noticeKind()}
    phase={phase()} seconds={c.online() ? c.seconds() : undefined} onDismiss={() => c.warn('')}
    onCancel={c.active()?.cancel && !c.cancelling() ? () => void c.cancel() : undefined} cancelDisabled={!c.online()}
    onReconnect={reconnect() ? () => void c.reconnect() : undefined}/>
}
