// 接收真实 stdio RPC 帧；登记次数由测试通过 observe 独立读回。
import { readFileSync } from 'node:fs'
import { isDeepStrictEqual } from 'node:util'
const wire = JSON.parse(readFileSync(new URL('./window-wire.json', import.meta.url), 'utf8'))
const windows = ['sheet', 'mail'].map(windowId => ({ windowId, title: windowId, app: 'fixture' }))
const paint = { id:'Fixture.Paint', displayName:'Paint', executable:'C:\\apps\\paint.exe', source:'shell' }
const focusError = { error: { code: -32001, message: 'foreground changed', data: { kind: 'foreground_changed', dispatched: 'not_sent' } } }
let buffered = Buffer.alloc(0)
let count = 0
let foreground = process.env.FIXTURE_NO_FOREGROUND ? null : 'sheet'
let launching = false
let policy = { defaultAppAccess: 'allow' }
let observedWindow
let desktopObservation = 0
const events = []
function snapshot() {
  const result = {
    foregroundId: foreground,
    foregroundExecutable: foreground === 'paint' ? process.env.FIXTURE_PAINT_PATH ?? paint.executable : null,
    windows: windows.map(w => ({ ...w, focused:w.windowId === foreground })),
  }
  if (launching) {
    launching = false
    foreground = 'paint'
    if (!windows.some(w => w.windowId === foreground)) windows.push({windowId:foreground, title:'Untitled', app:'paint.exe'})
  }
  return result
}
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
    if (method === process.env.FIXTURE_INTERRUPT_METHOD) {
      delete process.env.FIXTURE_INTERRUPT_METHOD
      const kind = process.env.FIXTURE_INTERRUPT_KIND
      const code = { pointer_moved: -32014, user_takeover: -32014, input_outcome_unknown: -32009 }[kind] ?? -32001
      const dispatched = code === -32001 ? 'not_sent' : 'possibly_sent'
      write({ id, error: { code, message: kind, data: { kind, dispatched } } })
      continue
    }
    if (process.env.FIXTURE_CURSOR_STYLE && (method === 'capture_desktop' || method === 'observe') &&
        (params.cursorStyle !== process.env.FIXTURE_CURSOR_STYLE || (method === 'observe' && params.maxWidth !== 0))) {
      write({ id, error: { code: -32602, message: 'unexpected cursor style or screenshot resolution' } })
      continue
    }
    let body
    if (method === 'turn.start') {
      if (params.reloadPolicy) policy = { defaultAppAccess: 'allow' }
      body = { result: { turnId: params.turnId, epoch: process.pid } }
    } else if (method === 'turn.end') {
      desktopObservation = 0
      const expired = process.env.FIXTURE_EXPIRE_ON_END === '1'
      if (expired) write({ method: 'event.state', params: { phase: 'expired' } })
      body = process.env.FIXTURE_END_FAILS
        ? { error: { code: -32603, message: 'fixture: cleanup failed' } }
        : { result: { ok: true, wasActive: !expired } }
    } else if (method === 'click' && params.observationId === 'v') {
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
    } else if (method === 'capture_desktop') {
      if (desktopObservation === 1 && process.env.FIXTURE_FAILED_REFRESH) {
        delete process.env.FIXTURE_FAILED_REFRESH
        write({id, error:{code:-32603, message:'fixture: capture failed'}})
        continue
      }
      body = { result: { id: String(++desktopObservation), width: 100, height: 50, originX: -200, originY: 20,
        sourceWidth: 200, sourceHeight: 100, mediaType:'image/jpeg', data:'YWJj', bytes:3 } }
      if (params.display === 2 && params.overview) {
        Object.assign(body.result, { display: 2, displayCount: 3, dragReleased: true, overview: { mediaType: 'image/jpeg', data: 'ZGVm', bytes: 3 } })
      }
    } else if (method === 'guide_step') {
      body = { result: { status: params.waitFor === 'confirm' ? 'timeout' : 'observed' } }
    } else if (!desktopObservation && ['desktop_click','desktop_move','desktop_scroll','desktop_mouse_down'].includes(method)) {
      body = { error: { code:-32602, message:'Take a new desktop screenshot before sending input', data:{ dispatched:'not_sent' } } }
    } else if (method === 'desktop_click') {
      if (!isDeepStrictEqual(params,{x:25,y:10,clickCount:2,button:'left'})) {
        body = { error: { code:-32602, message:'desktop_click does not match screenshot pixels', data:{ dispatched:'not_sent' } } }
      }
      else if (process.env.FIXTURE_PARTIAL_CLICK) body = { result:{ dispatched:'possibly_sent', route:'send_input' } }
      else body = { result:{ dispatched:'sent', route:'send_input' } }
    } else if (method === 'desktop_cancel' || method === 'desktop_close') {
      events.push([method, params])
      body = { result: { ok: true, stopped: false } }
    } else if (['desktop_move', 'desktop_scroll', 'desktop_mouse_down', 'desktop_mouse_up',
                'desktop_press_key', 'desktop_type_text', 'desktop_paste'].includes(method)) {
      events.push([method, params])
      if (method === 'desktop_move' && process.env.FIXTURE_STALL_MOVE) continue
      if (method === 'desktop_move' && process.env.FIXTURE_MOVE_FAILS) {
        body = { error: { code: -32602, message: 'fixture: display changed', data: { dispatched: 'not_sent' } } }
      } else {
        body = { result: { dispatched:'sent', route:method === 'desktop_paste' ? 'clipboard' : 'send_input' } }
      }
    } else if (method === 'capabilities') {
      body = { result: { ...wire.capabilities, inputInterruption: true, epoch: process.pid, isolatedTurns: !process.env.FIXTURE_LEGACY_TURNS,
        ...(process.env.FIXTURE_LEGACY_DESKTOP ? { desktopView:true } : { desktopScreenshotPixels:true }), foregroundHandoff: process.env.FIXTURE_OLD_ACTIONS !== '1', desktopLease: process.env.FIXTURE_NO_LEASE !== '1',
        observedActions: process.env.FIXTURE_OLD_ACTIONS !== '1', protocolVersion: Number(process.env.FIXTURE_PROTOCOL ?? wire.capabilities.protocolVersion) } }
    } else if (method === 'policy.get') {
      body = { result: { policy } }
    } else if (method === 'policy.set') {
      policy = params.policy
      body = { result: { policy } }
    } else if (method === 'list_apps') {
      const current = snapshot()
      const open = current.windows.filter(w => w.app === 'paint.exe').map(w => w.windowId)
      body = { result: { ...current, apps: [
        {...paint, windowIds:open},
        {id:'Fixture.Office', displayName:'Office', windowIds:current.windows.filter(w => w.app === 'fixture').map(w => w.windowId)},
      ] } }
    } else if (method === 'launch_app') {
      if (params.app !== paint.id) {
        body = { error: { code:-32602, message:'unknown application' } }
      } else if ('expectedForeground' in params && params.expectedForeground !== foreground) {
        body = focusError
      } else if (policy.defaultAppAccess === 'deny') {
        body = { error: { code:-32011, message:'denied by application policy', data:{dispatched:'not_sent'} } }
      } else {
        events.push([method, params])
        foreground = null
        launching = true
        body = { result: { ok:true, app:paint.id, displayName:paint.displayName, executable:paint.executable, productName:'Fixture Paint', signer:null } }
      }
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
    } else if (method === 'stop_audio_recording') {
      body = { result: { mediaType: 'audio/wav', data: Buffer.alloc(128 * 1024, 42).toString('base64') } }
    } else if (method === 'list_windows') {
      body = { result:snapshot() }
    } else if (method === 'observe' && params.includeScreenshot && params.windowId !== foreground) {
      body = focusError
    } else if (method === 'observe') {
      observedWindow = params.windowId
      body = { result: {
        window: windows.find(w => w.windowId === params.windowId),
        observationId: 'v', documentText: events.length ? JSON.stringify(events) : String(count), elements: { entry: {} },
        focusedElement: { role: 'edit', name: 'entry' },
        keyboard: params.includeTree && foreground === observedWindow ? { element: 'entry', canType: true } : null,
        screenshots: params.includeScreenshot ? [{ id: 'frame', width: 10, height: 5, mediaType: 'image/png', data: 'Y3Vh', bytes: 3 }] : [],
      } }
    } else {
      body = { result: {} }
    }
    write({ id, ...body })
    if (method === 'desktop_press_key') write({ method: 'event.dispatch', params: { kind: method } })
    if (method === 'observe' && process.env.FIXTURE_ESCAPE_AFTER_OBSERVE) process.exit(130)
    if (method === 'observe' && process.env.FIXTURE_EXPIRE_AFTER_OBSERVE) {
      write({ method:'event.state', params:{phase:'expired'} })
    }
    if (method === 'shutdown') process.stdin.destroy()
  }
}
