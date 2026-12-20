import { parentPort, receiveMessageOnPort, workerData } from 'node:worker_threads'
import variant from '@jitl/quickjs-wasmfile-release-sync'
import { newQuickJSWASMModuleFromVariant, Scope, type QuickJSHandle } from 'quickjs-emscripten-core'

const port = parentPort!
const { flag, mode }: { flag: Int32Array; mode: import('./kernel.js').ComputerMode } = workerData
const ctx = (await newQuickJSWASMModuleFromVariant(variant)).newContext()
const rt = ctx.runtime
rt.setMemoryLimit(32 * 1024 * 1024)
rt.setMaxStackSize(512 * 1024)
let running = false

// Only this worker waits for OS calls. The Node host remains free to abort the turn.
const bridge = ctx.newFunction('callHost', (method, ref, payload) => {
  if (!running) throw new Error('No active computer cell')
  const json = ctx.getString(payload!)
  const name = ctx.getString(method!)
  if (Buffer.byteLength(json) > 256 * 1024) throw new Error('Host arguments exceed the size limit')
  Atomics.store(flag, 0, 0)
  port.postMessage({ type: 'call', method: name,
    ref: ctx.typeof(ref!) === 'string' ? ctx.getString(ref!) : null, json })
  Atomics.wait(flag, 0, 0)
  return ctx.newString(receiveMessageOnPort(port)!.message)
})
ctx.setProp(ctx.global, 'callHost', bridge)
bridge.dispose()

// Timers belong to the active cell. Only its dedicated worker sleeps; aborting the
// kernel still terminates it immediately. Never run a detached callback in a later cell.
const timers = new Map<number, { due: number; callback: QuickJSHandle }>()
let timerId = 0
Scope.withScope(scope => {
  const schedule = scope.manage(ctx.newFunction('setTimeout', (fn, delay) => {
    if (!running || !fn || ctx.typeof(fn) !== 'function') throw new Error('setTimeout expects a callback')
    if (timers.size >= 128) throw new Error('Cell timer limit reached')
    const ms = delay ? ctx.getNumber(delay) : 0
    const id = ++timerId
    timers.set(id, { due: performance.now() + Math.max(0, ms || 0), callback: fn.dup() })
    return ctx.newNumber(id)
  }))
  const clear = scope.manage(ctx.newFunction('clearTimeout', id => {
    const key = id && ctx.getNumber(id)
    if (key !== undefined) { timers.get(key)?.callback.dispose(); timers.delete(key) }
  }))
  ctx.setProp(ctx.global, 'setTimeout', schedule)
  ctx.setProp(ctx.global, 'clearTimeout', clear)
})

// Bind real references inside closures. Guest-supplied JSON never supplies a window/view ref.
const setup = `
(() => {
  const send = globalThis.callHost
  delete globalThis.callHost
  const { parse, stringify } = JSON
  const { freeze, defineProperty } = Object
  const hostError = Error
  let turn = 0
  function call(method, ref, args) {
    const reply = parse(send(method, ref, stringify(args)))
    if (reply.ok) return reply.result
    const error = new hostError(reply.message)
    error.code = reply.code
    error.dispatched = reply.dispatched
    throw error
  }
  const annotations = ref => ({
    highlight: async mark => call('annotate', ref, [[{ type: 'rect', ...mark }]]),
    arrow: async mark => call('annotate', ref, [[{ ...mark, type: 'arrow' }]]),
    annotate: async marks => call('annotate', ref, [marks]),
    clearAnnotations: async () => call('clearAnnotations', null, [])
  })
  const write = text => call('show', null, [text])
  defineProperty(globalThis, 'nodeRepl', { value: freeze({ write }) })
  ${mode === 'window' ? `
  const views = new WeakMap()
  const setView = views.set.bind(views), getView = views.get.bind(views)
  function view({ ref, ...info }) {
    const action = name => arg => call(name, ref, [arg])
    const result = freeze({ ...info, ...annotations(ref), click: action('click'), type: action('type'),
      press: action('press'), scroll: action('scroll'), drag: action('drag') })
    setView(result, ref)
    return result
  }
  function window({ ref, ...info }) {
    return freeze({ ...info, observe: (options = {}) => view(call('observe', ref, [options])),
      activate: () => call('activate', ref, []) })
  }
  defineProperty(globalThis, 'computer', { value: freeze({
    windows() {
      const list = call('windows', null, [])
      for (let i = 0; i < list.length; i++) list[i] = window(list[i])
      return list
    },
    apps() {
      const list = call('apps', null, [])
      for (let i = 0; i < list.length; i++) {
        const app = list[i], id = app.id, created = turn
        for (let j = 0; j < app.windows.length; j++) app.windows[j] = window(app.windows[j])
        list[i] = freeze({ ...app, launch() {
          if (created !== turn) throw new hostError('application expired; enumerate again')
          return call('launch', id, [])
        } })
      }
      return list
    }
  }) })
  defineProperty(globalThis, 'show', { value(value) {
    const ref = getView(value)
    if (ref !== undefined) call('showView', ref, [])
    else write(value)
  } })
  ` : `
  const input = method => async value => { call('desktopInput', method, [value]) }
  let nextDrag = 0
  function withDrag(id, action) {
    try { return action() }
    catch (error) {
      // Guest getters and argument serialization can fail before the host sees a move.
      call('cancelDrag', id, [])
      throw error
    }
  }
  defineProperty(globalThis, 'desktop', { value: freeze({
    target: 'windows_desktop', ...annotations(null),
    observe: async (options = {}) => call('desktopObserve', null, [options]),
    click: input('click'), doubleClick: input('doubleClick'), move: input('move'), scroll: input('scroll'),
    async drag(path) {
      if (!Array.isArray(path) || path.length < 2) throw new hostError('drag requires at least two points')
      const [first, ...rest] = path
      const id = String(++nextDrag)
      withDrag(id, () => {
        call('desktopInput', 'start', [first, id])
        for (const point of rest) call('desktopInput', 'moveTo', [point, id])
        call('desktopInput', 'end', [null, id])
      })
    },
    type: input('type'), press: input('press'), paste: input('paste'),
    dragHandle() {
      const created = turn
      const id = String(++nextDrag)
      let state = 'idle'
      function step(method, expected, next) {
        return async point => {
          if (created !== turn) throw new hostError('drag handle expired; create a new handle')
          if (state !== expected) throw new hostError('drag handle ' + method + ' is not available in state ' + state)
          state = next
          try { withDrag(id, () => call('desktopInput', method, [point, id])) }
          catch (error) { state = 'ended'; throw error }
        }
      }
      return freeze({ start: step('start','idle','dragging'), moveTo: step('moveTo','dragging','dragging'), end: step('end','dragging','ended') })
    },
    close: async () => { call('desktopClose', null, []) }
  }) })
  defineProperty(globalThis, 'show', { value: write })
  `}
  return () => { turn++ }
})()
`
const endTurn = ctx.unwrapResult(ctx.evalCode(setup, 'computer-bootstrap.js'))

// QuickJS JS_EVAL_TYPE_GLOBAL | JS_EVAL_FLAG_ASYNC: await with persistent global bindings.
const ASYNC_GLOBAL = 1 << 7

function describe(handle: QuickJSHandle, scope: Scope) {
  // Reading guest error properties can invoke accessors after evaluation has failed.
  running = false
  if (ctx.typeof(handle) === 'string') return { message: ctx.getString(handle).slice(0, 8192) }
  const field = (name: string) => {
    const value = scope.manage(ctx.getProp(handle, name))
    const type = ctx.typeof(value)
    if (name === 'code' && type === 'number') return ctx.getNumber(value)
    if (type === 'string') return ctx.getString(value).slice(0, 8192)
  }
  return { message: field('message') ?? 'Computer cell failed', code: field('code'),
    dispatched: field('dispatched') }
}

function run(source: string, scope: Scope) {
  const result = scope.manage(ctx.evalCode(source, 'computer-cell.js', ASYNC_GLOBAL))
  if (result.error) return { error: describe(result.error, scope) }
  for (;;) {
    const state = ctx.getPromiseState(result.value)
    if (state.type === 'rejected') {
      return { error: describe(scope.manage(state.error), scope) }
    }
    if (state.type === 'fulfilled') {
      state.value.dispose()
      return {}
    }
    const job = rt.executePendingJobs(1)
    if (job.error) return { fatal: true, error: describe(scope.manage(job.error), scope) }
    if (!job.value) {
      const next = [...timers.entries()].sort((a, b) => a[1].due - b[1].due)[0]
      if (!next) return { fatal: true, error: { message: 'Cell awaits an unresolved promise' } }
      const [id, { callback, due }] = next
      Atomics.wait(flag, 0, Atomics.load(flag, 0), Math.max(0, due - performance.now()))
      timers.delete(id)
      const fired = scope.manage(ctx.callFunction(callback, ctx.undefined))
      callback.dispose()
      if (fired.error) return { error: describe(fired.error, scope) }
    }
  }
}

port.on('message', (source: string | null) => {
  if (source === null) {
    ctx.unwrapResult(ctx.callFunction(endTurn, ctx.undefined)).dispose()
    return
  }
  running = true
  try {
    const result = Scope.withScope(scope => run(source, scope))
    port.postMessage(rt.hasPendingJob() || timers.size
      ? { type: 'end', fatal: true, error: result.error ?? { message: 'Cell left outstanding promise jobs or timers' } }
      : { type: 'end', ...result })
  } finally {
    running = false
    for (const timer of timers.values()) timer.callback.dispose()
    timers.clear()
  }
})
port.postMessage('ready')
