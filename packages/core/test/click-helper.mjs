// 接收真实 stdio RPC 帧；登记次数由测试通过 observe 独立读回。
import { readFileSync } from 'node:fs'
import { isDeepStrictEqual } from 'node:util'
const wire = JSON.parse(readFileSync(new URL('./window-wire.json', import.meta.url), 'utf8'))
const windows = ['sheet', 'mail'].map(windowId => ({ windowId, title: windowId, app: 'fixture' }))
const focusError = { error: { code: -32001, message: 'foreground changed', data: { kind: 'foreground_changed', dispatched: 'not_sent' } } }
let buffered = Buffer.alloc(0)
let count = 0
let foreground = 'sheet'
let policy = { defaultAppAccess: 'allow' }
let observedWindow
let desktopObservation = 0
const events = []
function write(message) {
  const frame = Buffer.from(JSON.stringify({ jsonrpc: '2.0', ...message }))
  const header = Buffer.alloc(4)
  header.writeUInt32LE(frame.length)
  process.stdout.write(Buffer.concat([header, frame]))
}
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
        body = focusError
      } else if (foreground === 'mail' && isDeepStrictEqual(params, { ...wire.pixel, clickCount:2, expectApp:'Sheet' })) {
        foreground = 'sheet'
        body = { result: { dispatched:'sent', route:'send_input', elapsedMs:1, handoffWindowId:foreground } }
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
    } else if (['view_type', 'view_press', 'view_scroll', 'view_drag'].includes(method)) {
      if (foreground !== observedWindow) body = focusError
      else if (method === 'view_type' && process.env.FIXTURE_KEYBOARD_FOCUS_CHANGED) {
        body = { error: { code: -32001, message: 'keyboard selection changed', data: { kind: 'keyboard_focus_changed', dispatched: 'not_sent' } } }
      } else {
        events.push([method, params])
        body = { result: { dispatched: 'sent', route: 'send_input', elapsedMs: 1 } }
      }
    } else if (method === 'shell_show') {
      if (params.expectedForeground !== foreground) body = focusError
      else { foreground = 'desktop'; body = { result: { surfaceId: foreground } } }
    } else if (method === 'shell_icons') {
      const observationId = String(++desktopObservation)
      body = { result: { surfaceId:'desktop', observationId, icons:[{id:observationId + '-1',name:'Launcher'}] } }
    } else if (method === 'shell_open') {
      if (foreground !== 'desktop' || params.observationId !== String(desktopObservation) || params.elementId !== desktopObservation + '-1') body = focusError
      else {
        foreground = 'mail'
        body = { result: { dispatched:'sent', route:'send_input', elapsedMs:1,
          ...(process.env.FIXTURE_UNVERIFIED_HANDOFF ? { foregroundChanged:true } : { handoffWindowId:foreground }) } }
      }
    } else if (method === 'capabilities') {
      body = { result: { ...wire.capabilities, desktopIcons:true, foregroundHandoff: process.env.FIXTURE_OLD_ACTIONS !== '1', desktopLease: process.env.FIXTURE_NO_LEASE !== '1',
        observedActions: process.env.FIXTURE_OLD_ACTIONS !== '1', protocolVersion: Number(process.env.FIXTURE_PROTOCOL ?? wire.capabilities.protocolVersion) } }
    } else if (method === 'policy.get') {
      body = { result: { policy } }
    } else if (method === 'policy.set') {
      policy = params.policy
      body = { result: { policy } }
    } else if (method === 'activate_window') {
      if (policy.defaultAppAccess === 'deny') {
        body = { error: { code: -32011, message: 'denied by application policy', data: { dispatched:'not_sent' } } }
      } else if (policy.defaultAppAccess === 'approve') {
        body = { error: { code: -32012, message: 'application approval required', data: { dispatched:'not_sent' } } }
      } else if (params.expectedForeground && params.expectedForeground !== foreground) {
        body = focusError
      } else {
        foreground = params.windowId
        body = { result: {} }
      }
    } else if (method === 'list_windows') {
      body = { result: { foregroundId: process.env.FIXTURE_NO_FOREGROUND ? null : foreground,
        windows: windows.map(w => ({ ...w, focused: w.windowId === foreground })) } }
    } else if (method === 'observe' && params.includeScreenshot && params.windowId !== foreground) {
      body = focusError
    } else if (method === 'observe') {
      observedWindow = params.windowId
      body = { result: {
        window: windows.find(w => w.windowId === params.windowId),
        observationId: 'v', documentText: events.length ? JSON.stringify(events) : String(count), elements: { entry: {} },
        focusedElement: { role: 'edit', name: 'entry' },
        keyboard: params.includeTree && foreground === observedWindow ? { element: 'entry', canType: true } : null,
        screenshots: [{ id: 'frame', width: 10, height: 5, mediaType: 'image/png', data: 'Y3Vh', bytes: 3 }],
      } }
    } else {
      body = { result: {} }
    }
    write({ id, ...body })
    if (method === 'observe' && process.env.FIXTURE_EXPIRE_AFTER_OBSERVE) {
      write({ method:'event.state', params:{phase:'expired'} })
    }
    if (method === 'shutdown') process.stdin.destroy()
  }
}
