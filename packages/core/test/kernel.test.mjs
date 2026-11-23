import assert from 'node:assert/strict'
import { test } from 'node:test'
import { ComputerKernel } from '../lib/chatluna/kernel.js'

async function make(t, invoke) {
  const kernel = await ComputerKernel.create()
  t.after(() => kernel.dispose())
  return (code, signal = new AbortController().signal) => kernel.run(code, invoke, signal)
}

test('two cells retain window and view capabilities without exposing their handles', async t => {
  const calls = []
  const run = await make(t, async (method, args) => {
    calls.push([method, args])
    if (method === 'windows') return [{ ref: 'w1', title: 'Notes' }]
    if (method === 'apps') return [{ id: 'Notes.Id', displayName: 'Notes', windows:[{ref:'w1', title:'Notes'}] }]
    if (method === 'observe') return { ref: 'v1', text: 'abc' }
    if (method === 'click') throw Object.assign(new Error('View changed'), { code: -32001, dispatched: 'not_sent' })
  })
  await run('const [win] = await computer.windows(); var local = 3; show(win)')
  await run('await win.activate(); let seen = await win.observe({tree:true}); show(seen)')
  await assert.rejects(run('await seen.click({element: "obs-4-8"})'), { message: 'View changed', code: -32001, dispatched: 'not_sent' })
  await run('show([typeof local, typeof require, typeof process, typeof fetch, typeof callHost]); show({...seen})')
  await run('var [app] = await computer.apps(); show(app.windows[0]); app.launch.call({id:"other"}, "other")')
  assert.deepEqual(calls, [
    ['windows', []], ['show', [{title: 'Notes'}]], ['activate', ['w1']],
    ['observe', ['w1', {tree: true}]], ['showView', ['v1']], ['click', ['v1', {element: 'obs-4-8'}]],
    ['show', [['number', ...Array(4).fill('undefined')]]], ['show', [{text: 'abc'}]], ['apps', []],
    ['show', [{title:'Notes'}]], ['launch', ['Notes.Id']]
  ])
  await assert.rejects(run("await import('node:fs')"))
})

test('the host can cancel a CPU loop and queued microtasks never cross cells', async t => {
  let called = false
  const run = await make(t, () => { called = true })
  await assert.rejects(run('while (true) {}', AbortSignal.timeout(50)), /aborted/)
  await assert.rejects(run('show(1)'), /closed/)
  const detached = await make(t, () => { called = true })
  await assert.rejects(detached('Promise.resolve().then(() => show(1))'), /outstanding/)
  await assert.rejects(detached('show(2)'), /closed/)
  assert.equal(called, false)
})

test('the wall deadline also closes a cell waiting for the host', async t => {
  const dispatched = Promise.withResolvers()
  const run = await make(t, () => { dispatched.resolve(); return new Promise(() => {}) })
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const cell = run('computer.windows()')
  await dispatched.promise
  t.mock.timers.tick(30_000)
  await assert.rejects(cell, /timed out/)
  await assert.rejects(run('show(1)'), /closed/)
})

test('a closed worker drops a late host response without dispatching subsequent operations', async t => {
  const calls = []
  const dispatched = Promise.withResolvers(), response = Promise.withResolvers()
  const kernel = await ComputerKernel.create()
  t.after(() => kernel.dispose())
  const cell = kernel.run('computer.windows(); show(2)', async op => {
    calls.push(op)
    dispatched.resolve()
    return response.promise
  }, new AbortController().signal)
  await dispatched.promise
  kernel.dispose()
  await assert.rejects(cell, /closed/)
  response.resolve([])
  await new Promise(resolve => setImmediate(resolve))
  assert.deepEqual(calls, ['windows'])
})

test('rejects oversized cells and unavailable promise continuations', async t => {
  const run = await make(t, () => assert.fail('unexpected host call'))
  await assert.rejects(run(' '.repeat(65537)), /64 KiB/)
  await assert.rejects(run('await new Promise(() => {})'), /unresolved/)
})

test('a cell can wait for a window transition; detached timers cannot act in the next cell', async t => {
  const values = []
  const run = await make(t, async (_, [value]) => { values.push(value) })
  await run('var id=setTimeout(()=>show("canceled"),0); clearTimeout(id); await new Promise(r=>setTimeout(r,15)); show("ready")')
  await assert.rejects(run('setTimeout(()=>show("late"),10)'), /outstanding/)
  assert.deepEqual(values, ['ready'])
})
