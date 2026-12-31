import { InvalidResponse, requestError } from './boundary.ts'

export class RequestFailure extends Error {
  readonly status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

export function errorMessage(error: unknown): string {
  if (error instanceof DOMException && error.name === 'TimeoutError') return '主机响应超时，请检查连接后再试。'
  if (error instanceof InvalidResponse) return error.message
  if (error instanceof SyntaxError || error instanceof TypeError || error instanceof DOMException)
    return '主机返回的数据不完整，请重新连接。'
  return error instanceof Error ? error.message : '操作未完成，请稍后重试。'
}

export async function apiRequest(path: string, body?: object, headers: Record<string, string> = {}) {
  let response: Response
  try {
    response = await fetch('/api/' + path, {
      cache: 'no-store',
      headers: body ? { 'Content-Type': 'application/json' } : headers,
      method: body ? 'POST' : 'GET',
      body: body && JSON.stringify(body),
      signal: AbortSignal.timeout(15000),
    })
  } catch (e) {
    if (e instanceof DOMException && e.name === 'TimeoutError') throw e
    throw Error('连接中断，请检查网络和主机。正在重新连接…')
  }
  if (!response.ok) {
    const detail = requestError(await response.json().catch(() => null))
    const fallback = response.status === 413 ? '输入太长，请缩短内容或分段发送。'
      : response.status === 408 ? '上传超时，请在网络恢复后重试。' : '主机未能完成请求，请稍后重试。'
    throw new RequestFailure(response.status, detail || fallback)
  }
  return response
}

export type EventStreamHandlers = {
  onOpen?: (events: EventSource) => void
  onMessage?: (events: EventSource) => void
  onError?: (events: EventSource) => void
}

export function openEventStream(path: string, handlers: EventStreamHandlers): EventSource {
  const events = new EventSource(path)
  events.onopen = () => handlers.onOpen?.(events)
  events.onmessage = () => handlers.onMessage?.(events)
  events.onerror = () => handlers.onError?.(events)
  return events
}

export function triggerBlobDownload(blob: Blob, filename: string): void {
  const link = document.createElement('a')
  link.href = URL.createObjectURL(blob)
  link.download = filename
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 30000)
}
