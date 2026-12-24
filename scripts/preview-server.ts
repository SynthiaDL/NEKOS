import type { Server } from 'node:http'

export type PreviewAsset = [type: string, content: string | Buffer]

export function localAddress(server: Server) {
  const address = server.address()
  if (!address || typeof address === 'string') throw Error('Expected a listening TCP server')
  return address
}

export async function listenLocal(server: Server, port = 0) {
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject).listen(port, '127.0.0.1', () => {
      server.off('error', reject)
      resolve()
    })
  })
  return 'http://127.0.0.1:' + localAddress(server).port + '/'
}
