import { parentPort, receiveMessageOnPort, workerData } from 'node:worker_threads'
import variant from '@jitl/quickjs-wasmfile-release-sync'
import { newQuickJSWASMModuleFromVariant, Scope, type QuickJSHandle } from 'quickjs-emscripten-core'

const port = parentPort!
const flag: Int32Array = workerData
const ctx = (await newQuickJSWASMModuleFromVariant(variant)).newContext()
const rt = ctx.runtime
rt.setMemoryLimit(32 * 1024 * 1024)
rt.setMaxStackSize(512 * 1024)
let running = false

// Only this worker waits for OS calls. The Node host remains free to abort the turn.
const bridge = ctx.newFunction('callHost', (method, ref, payload) => {
  if (!running) throw new Error('No active computer cell')
  const json = ctx.getString(payload!)
  if (Buffer.byteLength(json) > 256 * 1024) throw new Error('Host arguments exceed 256 KiB')
  Atomics.store(flag, 0, 0)
  port.postMessage({ type: 'call', method: ctx.getString(method!),
    ref: ctx.typeof(ref!) === 'string' ? ctx.getString(ref!) : null, json })
  Atomics.wait(flag, 0, 0)
  return ctx.newString(receiveMessageOnPort(port)!.message)
})
ctx.setProp(ctx.global, 'callHost', bridge)
bridge.dispose()

// Bind real references inside closures. Guest-supplied JSON never supplies a window/view ref.
const setup = `
(() => {
  const send = globalThis.callHost
  delete globalThis.callHost
  const { parse, stringify } = JSON
  const { freeze, defineProperty } = Object
  const hostError = Error
  const views = new WeakMap()
  const setView = views.set.bind(views), getView = views.get.bind(views)
  function call(method, ref, args) {
    const reply = parse(send(method, ref, stringify(args)))
    if (reply.ok) return reply.result
    const error = new hostError(reply.message)
    error.code = reply.code
    error.dispatched = reply.dispatched
    throw error
  }
  function view({ ref, ...info }) {
    const action = name => arg => call(name, ref, [arg])
    const result = freeze({ ...info, click: action('click'), type: action('type'),
      press: action('press'), scroll: action('scroll'), drag: action('drag') })
    setView(result, ref)
    return result
  }
  function window({ ref, ...info }) {
    return freeze({ ...info, observe: (options = {}) => view(call('observe', ref, [options])),
      activate: () => call('activate', ref, []) })
  }
  defineProperty(globalThis, 'computer', { value: freeze({ windows() {
    const list = call('windows', null, [])
    for (let i = 0; i < list.length; i++) list[i] = window(list[i])
    return list
  }, desktop() {
    const {ref, icons} = call('desktop', null, [])
    return freeze({icons, open: id => call('openIcon', ref, [id])})
  }, showDesktop: () => call('showDesktop', null, []) }) })
  defineProperty(globalThis, 'show', { value(value) {
    const ref = getView(value)
    if (ref !== undefined) call('showView', ref, [])
    else call('show', null, [value])
  } })
})()
`
ctx.unwrapResult(ctx.evalCode(setup, 'computer-bootstrap.js')).dispose()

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
  for (let jobs = 0; ; jobs++) {
    const state = ctx.getPromiseState(result.value)
    if (state.type === 'rejected') {
      return { error: describe(scope.manage(state.error), scope) }
    }
    if (state.type === 'fulfilled') {
      state.value.dispose()
      return {}
    }
    if (jobs === 4096) return { fatal: true, error: { message: 'Cell exceeded its promise job limit' } }
    const job = rt.executePendingJobs(1)
    if (job.error) return { fatal: true, error: describe(scope.manage(job.error), scope) }
    if (!job.value) return { fatal: true, error: { message: 'Cell awaits an unresolved promise' } }
  }
}

port.on('message', (source: string) => {
  running = true
  try {
    const result = Scope.withScope(scope => run(source, scope))
    port.postMessage(rt.hasPendingJob()
      ? { type: 'end', fatal: true, error: result.error ?? { message: 'Cell left outstanding promise jobs' } }
      : { type: 'end', ...result })
  } finally { running = false }
})
port.postMessage('ready')
