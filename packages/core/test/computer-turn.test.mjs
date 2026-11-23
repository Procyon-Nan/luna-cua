import assert from 'node:assert/strict'
import test from 'node:test'
import { apply } from '../lib/chatluna/index.js'
import { DesktopCell } from '../lib/chatluna/desktop-cell.js'
import { Session } from '../lib/session.js'
import { fileURLToPath } from 'node:url'

function fixture(t, open, config = {}) {
  const hooks = new Map(), tools = []
  let dispose
  t.mock.method(DesktopCell, 'open', open)
  apply({
    logger: { warn: (...args) => assert.fail(args.join(' ')) },
    on: (name, hook) => hooks.set(name, hook),
    tools: { define: tool => tools.push(tool) },
    effect: setup => { dispose = setup() },
  }, config)
  assert.deepEqual(tools.map(t => t.name), ['computer_run'])
  t.after(() => dispose())
  const tool = tools[0]
  const agent = { id: 'foo:bar' }
  const begin = (turn, who = agent, signal = new AbortController().signal) =>
    hooks.get('agent/before-turn')({ agent: who, turn, signal })
  const run = (turn, code, who = agent, signal = new AbortController().signal) =>
    tool.run(tool.args({ code }), { turn: who.id + ':' + turn, agent: who, signal })
  return { hooks, begin, run, tool, agent, dispose }
}

test('tool permission covers window operations while keeping explicit helper policy', async t => {
  const helper = fileURLToPath(new URL('./click-helper.mjs', import.meta.url))
  for (const defaultAppAccess of ['approve', 'deny']) {
    const session = new Session({ binaryPath: process.execPath, args:[helper] })
    const policy = { defaultAppAccess, aumids:{deny:['blocked.exe']}, allowBrowserAndComputerUse:false }
    await session.setPolicy(policy)
    const cell = await DesktopCell.start(session, {}, 'fixture', new AbortController().signal)
    t.after(() => cell.close())
    const run = code => cell.run(code, new AbortController().signal)
    assert.deepEqual((await session.getPolicy()).policy, { ...policy, defaultAppAccess: defaultAppAccess === 'approve' ? 'allow' : 'deny' })
    await run('var [,mail] = await computer.windows()')
    if (defaultAppAccess === 'deny') {
      await assert.rejects(run('mail.activate()'), /denied by application policy/)
      await assert.rejects(run('var [app] = await computer.apps(); await app.launch()'), /denied by application policy/)
    } else {
      const result = await run('await mail.activate(); var view = await mail.observe({tree:true}); await view.type("example"); view = await mail.observe({tree:true}); await view.press("Tab")')
      assert.match(result.content.at(-1).text, /type: sent\s+press: sent/)
    }
  }
})

test('desktop mode rejects an application or URL restriction before exposing the desktop', async () => {
  const helper = fileURLToPath(new URL('./click-helper.mjs', import.meta.url))
  for (const rule of [{aumids:{deny:['blocked']}}, {browserUrlPolicy:{default:'deny'}}]) {
    const session = new Session({ binaryPath: process.execPath, args:[helper] })
    try {
      await session.setPolicy({defaultAppAccess:'allow', ...rule})
      await assert.rejects(DesktopCell.start(session, {mode:'desktop'}, 'fixture', new AbortController().signal), /policy|unrestricted/i)
    } finally { await session.dispose() }
  }
})

for (const mode of ['window', 'desktop']) {
  test(mode + ' exposes only its own instructions and forwards its mode to the cell', async t => {
    const f = fixture(t, async config => {
      assert.equal(config.mode, mode)
      return { async run() { return {content:[]} }, async close() {} }
    }, mode === 'window' ? {} : {mode})
    const [visible, hidden] = mode === 'window'
      ? [/computer\.apps\(\)/, /desktop\.get_screenshot/]
      : [/desktop\.get_screenshot/, /computer\.(?:apps|windows)/]
    assert.match(f.tool.description, visible)
    assert.doesNotMatch(f.tool.description, hidden)
    await f.begin(1)
    await f.run(1, 'show(1)')
  })
}

test('real agent/turn identity owns one cell; render.result delivers a file block', async t => {
  const block = { type: 'file', mediaType: 'image/png', data: { type: 'data', data: 'AA==' } }
  let opened = 0, closed = 0
  const f = fixture(t, async (config, key) => {
    assert.equal(config.enableWrites, false)
    assert.equal(key, 'foo:bar:1')
    opened++
    const state = []
    return {
      async run(code) {
        state.push(code)
        return { content: [{ type: 'text', text: state.join('/') }, block] }
      },
      async close() { closed++ },
    }
  }, { enableWrites: false })
  assert.deepEqual(f.tool.permission(), { name:'tool:computer_run', risk:'dangerous' })
  await assert.rejects(f.run(1, 'old'), /active ChatLuna/)
  await f.begin(1)
  await f.run(1, 'first')
  await assert.rejects(f.run(1, 'fake', { id: f.agent.id }), /active ChatLuna/)
  await assert.rejects(f.run(2, 'future'), /active ChatLuna/)
  const result = await f.run(1, 'next')
  const view = f.tool.render.result({}, JSON.parse(JSON.stringify(result)))
  assert.deepEqual(view.content, [{ type: 'text', text: 'first/next' }, block])
  f.hooks.get('chatluna/agent-turn')({ agent: f.agent })
  await f.begin(2)
  assert.equal(opened, 1)
  assert.equal(closed, 1)
  await assert.rejects(f.run(1, 'late'), /active ChatLuna/)
})

test('same turn serializes; competitors receive desktop_busy through the end of cleanup', async t => {
  const first = Promise.withResolvers(), started = Promise.withResolvers(), closing = Promise.withResolvers(), log = []
  const f = fixture(t, async () => ({
    async run(code) {
      log.push(code)
      if (code === 'first') { started.resolve(); await first.promise }
      return { content: [] }
    },
    close: () => closing.promise,
  }))
  const other = { id: 'other' }
  await f.begin(1)
  await f.begin(1, other)
  const a = f.run(1, 'first'), b = f.run(1, 'second')
  await started.promise
  await assert.rejects(f.run(1, 'competing', other), /desktop_busy/)
  assert.deepEqual(log, ['first'])
  first.resolve()
  await Promise.all([a, b])
  const failed = f.hooks.get('agent/turn-failed')({ agent: f.agent, turn: 1 })
  await assert.rejects(f.run(1, 'during close', other), /desktop_busy/)
  closing.resolve()
  await failed
  await f.run(1, 'after close', other)
  assert.deepEqual(log, ['first', 'second', 'after close'])
})

test('cleanup failure is reported without blocking the next desktop owner', async t => {
  const f = fixture(t, async (_, key) => ({
    async run() { return key },
    async close() { if (key.endsWith(':1')) throw Error('screenshot cleanup failed') },
  }))
  await f.begin(1)
  await f.run(1, 'first')
  await assert.rejects(f.hooks.get('agent/turn-failed')({ agent:f.agent, turn:1 }), /cleanup failed/)
  await f.begin(2)
  assert.equal(await f.run(2, 'next'), 'foo:bar:2')
})

for (const cause of ['tool timeout', 'agent stopped', 'unload']) {
  test(cause + ' fences the cell even when open settles late', async t => {
    const started = Promise.withResolvers(), opened = Promise.withResolvers()
    let closed = 0, ran = 0
    const f = fixture(t, async (_, key, signal) => {
      started.resolve()
      await opened.promise
      assert.ok(signal.aborted)
      return { async run() { ran++ }, async close() { closed++ } }
    })
    const stop = new AbortController(), timeout = new AbortController()
    await f.begin(3, f.agent, stop.signal)
    const request = f.run(3, 'late', f.agent, timeout.signal)
    await started.promise
    if (cause === 'tool timeout') timeout.abort()
    if (cause === 'agent stopped') stop.abort()
    if (cause === 'unload') f.dispose()
    opened.resolve()
    await assert.rejects(request, /desktop turn ended/)
    assert.equal(closed, 1)
    assert.equal(ran, 0)
    await assert.rejects(f.run(3, 'retry'), /active ChatLuna/)
  })
}

test('stop interrupts running code and rejects queued code before later turns can act', async t => {
  const started = Promise.withResolvers(), calls = []
  let closed = 0
  const f = fixture(t, async () => ({
    async run(code, signal) {
      calls.push(code)
      if (code !== 'blocked') return { content: [] }
      started.resolve()
      return new Promise((_, reject) => {
        signal.addEventListener('abort', () => reject(signal.reason), { once: true })
      })
    },
    async close() { closed++ },
  }))
  await f.begin(1)
  const timeout = new AbortController()
  const a = f.run(1, 'blocked', f.agent, timeout.signal)
  const b = f.run(1, 'queued')
  await started.promise
  timeout.abort()
  await Promise.all([assert.rejects(a, /desktop turn ended/), assert.rejects(b, /desktop turn ended/)])
  assert.equal(closed, 1)
  await f.begin(2)
  await f.run(2, 'new')
  await f.hooks.get('agent/turn-failed')({ agent: f.agent, turn: 1 })
  await f.run(2, 'still open')
  assert.deepEqual(calls, ['blocked', 'new', 'still open'])
})

test('fatal cell termination releases the desktop but preserves its last receipt', async t => {
  let closed = 0
  const receipt = { content: [{ type: 'text', text: 'click: sent' }] }
  const f = fixture(t, async () => ({
    isClosed: false,
    async run() { this.isClosed = true; return receipt },
    async close() { closed++ },
  }))
  await f.begin(1)
  assert.deepEqual(await f.run(1, 'partial'), receipt)
  assert.equal(closed, 1)
  await assert.rejects(f.run(1, 'replay'), /active ChatLuna/)
  const other = { id: 'other' }
  await f.begin(1, other)
  assert.deepEqual(await f.run(1, 'new', other), receipt)
})

test('settling a call does not unsubscribe the turn from a shared abort signal', async t => {
  const stop = new AbortController()
  let closed = false
  const f = fixture(t, async () => ({ async run() { return { content: [] } }, async close() { closed = true } }))
  await f.begin(1, f.agent, stop.signal)
  await f.run(1, 'done', f.agent, stop.signal)
  stop.abort()
  await new Promise(resolve => setImmediate(resolve))
  assert.equal(closed, true)
})

test('helper idle expiration releases the local owner while the ChatLuna turn is still live', async t => {
  const helper = fileURLToPath(new URL('./click-helper.mjs', import.meta.url))
  const f = fixture(t, (config, key, signal) =>
    DesktopCell.start(new Session({ binaryPath: process.execPath, args: [helper],
      env: { FIXTURE_EXPIRE_AFTER_OBSERVE: '1' } }), config, key, signal))
  const other = { id: 'other' }
  await f.begin(1)
  await f.begin(1, other)
  await f.run(1, 'var [w] = await computer.windows()')
  await assert.rejects(f.run(1, 'await w.observe(); while (true) {}'), /aborted|ended|closed/)
  await assert.rejects(f.run(1, 'show(1)'), /active ChatLuna/)
  assert.equal((await f.run(1, 'show(typeof w)', other)).content[0].text, 'undefined')
})

test('an Escape exit interrupts in-flight JS and prohibits reacquiring the desktop in the same turn', async t => {
  const helper = fileURLToPath(new URL('./click-helper.mjs', import.meta.url))
  const f = fixture(t, (config, key, signal) =>
    DesktopCell.start(new Session({ binaryPath: process.execPath, args:[helper],
      env:{FIXTURE_ESCAPE_AFTER_OBSERVE:'1'} }), config, key, signal))
  await f.begin(1)
  await f.run(1, 'var [w] = await computer.windows()')
  await assert.rejects(f.run(1, 'await w.observe(); while(true){}'), /stopped by the user with Escape/)
  await assert.rejects(f.run(1, 'show(1)'), /do not retry in this turn/)
  await f.begin(2)
  assert.equal((await f.run(2, 'show(2)')).content[0].text, '2')
})
