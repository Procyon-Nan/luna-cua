// 接收真实 stdio RPC 帧；登记次数由测试通过 observe 独立读回。
import { readFileSync } from 'node:fs'
import { isDeepStrictEqual } from 'node:util'
const wire = JSON.parse(readFileSync(new URL('./window-wire.json', import.meta.url), 'utf8'))
const windows = ['sheet', 'mail'].map(windowId => ({ windowId, title: windowId, app: 'fixture' }))
let buffered = Buffer.alloc(0)
let count = 0
let foreground = 'sheet'
let observedWindow
for await (const chunk of process.stdin) {
  buffered = Buffer.concat([buffered, chunk])
  while (buffered.length >= 4) {
    const size = buffered.readUInt32LE(0)
    if (buffered.length < 4 + size) break
    const { id, method, params } = JSON.parse(buffered.subarray(4, 4 + size))
    buffered = buffered.subarray(4 + size)
    let body
    if (method === 'click' && params.observationId === 'v') {
      if (foreground !== observedWindow) {
        body = { error: { code: -32001, message: 'fixture lost focus', data: { dispatched: 'not_sent' } } }
      } else if (!isDeepStrictEqual(params, wire.element) && !isDeepStrictEqual(params, wire.pixel)) {
        body = { error: { code: -32602, message: 'SDK click does not match protocol fixture' } }
      } else {
        ++count
        body = { result: { dispatched: 'sent', route: 'send_input', elapsedMs: 1 } }
      }
    } else if (method === 'click') {
      switch (params.elementId) {
        case 'stale':
          body = { error: { code: -32008, message: 'stale observation', data: { dispatched: 'not_sent' } } }
          break
        case 'drop-ack':
          ++count
          continue
        case 'close':
          process.exit(0)
        case 'unclassified':
          body = { error: { code: -32603, message: 'internal failure' } }
          break
        case 'malformed':
          body = { result: {} }
          break
        case 'non-object':
          process.stdout.write(Buffer.from([4, 0, 0, 0, ...Buffer.from('null')]))
          continue
        case 'partial':
          body = { result: { dispatched: 'possibly_sent', route: 'send_input', elapsedMs: 1 } }
          break
        default:
          ++count
          body = { result: { dispatched: 'sent', route: 'send_input', elapsedMs: 1 } }
      }
    } else if (method === 'capabilities') {
      body = { result: { ...wire.capabilities, protocolVersion: Number(process.env.FIXTURE_PROTOCOL ?? wire.capabilities.protocolVersion) } }
    } else if (method === 'activate_window') {
      foreground = params.windowId
      body = { result: {} }
    } else if (method === 'list_windows') {
      body = { result: { windows } }
    } else if (method === 'observe') {
      observedWindow = params.windowId
      body = { result: {
        window: windows.find(w => w.windowId === params.windowId),
        observationId: 'v', documentText: String(count), elements: { entry: {} },
        screenshots: [{ id: 'frame', width: 10, height: 5 }],
      } }
    } else {
      body = { result: {} }
    }
    const frame = Buffer.from(JSON.stringify({ jsonrpc: '2.0', id, ...body }))
    const header = Buffer.alloc(4)
    header.writeUInt32LE(frame.length)
    process.stdout.write(Buffer.concat([header, frame]))
    if (method === 'shutdown') process.stdin.destroy()
  }
}
