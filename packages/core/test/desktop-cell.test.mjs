import assert from 'node:assert/strict'
import test from 'node:test'
import timers from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { DesktopCell, DesktopEnvironment, DesktopHelper } from '../lib/runtime/index.js'
import { Session } from '../lib/session.js'

const helper = fileURLToPath(new URL('./click-helper.mjs', import.meta.url))
const signal = new AbortController().signal
const start = (config = {}, env) => {
  const session = new Session({ binaryPath: process.execPath, args: [helper], env })
  return { session, cell: DesktopCell.start(session, config, 'fixture', signal) }
}

function sharedHelper(t, env = {}, idleTimeoutMs = 60_000) {
  const runtime = new DesktopHelper({ binaryPath: process.execPath, args: [helper], env, idleTimeoutMs, requestTimeoutMs: 500 })
  t.after(() => runtime.dispose())
  return runtime
}

test('one helper serves distinct script heaps, detaches events and expires when idle', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const idle = 30 * 60_000
  const runtime = sharedHelper(t, {}, idle)
  const events = []
  const open = name => DesktopCell.open({
    helper: runtime, mode: 'desktop', onDispatch: () => events.push(name),
  }, name, signal)
  const first = await open('a')
  t.after(() => first.close())
  const epoch = runtime.epoch
  assert.notEqual(epoch, null)
  await assert.rejects(open('busy'), /desktop_busy/)
  await first.run('var a=1; await desktop.observe(); await desktop.press("Enter")', signal)
  await first.close()
  t.mock.timers.tick(idle - 1)
  const second = await open('b')
  t.after(() => second.close())
  t.mock.timers.tick(idle)
  assert.equal(runtime.epoch, epoch)
  await assert.rejects(second.run('await desktop.click({x:1,y:1})', signal), /new desktop screenshot/)
  const result = await second.run('show(typeof a); await desktop.observe(); await desktop.press("Tab")', signal)
  assert.equal(result.content[0].text, 'undefined')
  await second.close()
  assert.deepEqual(events, ['a', 'b'])
  t.mock.timers.tick(idle - 1)
  assert.equal(runtime.epoch, epoch)
  t.mock.timers.tick(1)
  assert.equal(runtime.epoch, null)
})

test('expiry arriving during turn.end confirms cleanup without discarding the helper', async t => {
  const helper = sharedHelper(t, { FIXTURE_EXPIRE_ON_END: '1' })
  const stopped = []
  const first = await DesktopCell.open({ helper, onStop: phase => stopped.push(phase) }, 'a', signal)
  const epoch = helper.epoch
  await first.close()
  const second = await DesktopCell.open({ helper }, 'b', signal)
  assert.equal(helper.epoch, epoch)
  await second.close()
  assert.deepEqual(stopped, ['expired'])
})

test('failed cleanup, missing policy isolation and timeouts retire the process', async t => {
  for (const reason of ['FIXTURE_END_FAILS', 'FIXTURE_LEGACY_TURNS', 'FIXTURE_STALL_MOVE']) {
    const runtime = sharedHelper(t, { [reason]: '1' })
    const cell = await DesktopCell.open({ helper: runtime, mode: 'desktop' }, reason, signal)
    if (reason === 'FIXTURE_STALL_MOVE') {
      await cell.run('await desktop.observe()', signal)
      await assert.rejects(cell.run('await desktop.drag([{x:1,y:1},{x:5,y:4}])', signal), /timed out[\s\S]*possibly_sent/)
      assert.ok(cell.isClosed)
    }
    if (reason === 'FIXTURE_END_FAILS') await assert.rejects(cell.close(), /cleanup failed/)
    else await cell.close()
    assert.equal(runtime.epoch, null)
  }
})

test('only bindings survive a desktop turn, with fresh input and drag state', async t => {
  const environment = new DesktopEnvironment('desktop')
  t.after(() => environment.dispose())
  const first = await start({ environment }).cell
  t.after(() => first.close())
  await first.run('const n=41; function next(){return n+1}; await desktop.observe(); var pen=desktop.dragHandle()', signal)
  const options = { environment, get binaryPath() { assert.fail('must reject before starting the helper') } }
  await assert.rejects(DesktopCell.open(options, 'busy', signal), /busy/)
  await first.close()
  assert.ok(environment.ready)
  const second = await start({ environment }).cell
  t.after(() => second.close())
  await assert.rejects(first.run('show(next())', signal), /closed/)
  assert.equal((await second.run('show(next())', signal)).content[0].text, '42')
  await assert.rejects(second.run('await desktop.press("Enter")', signal), /new desktop screenshot/)
  await second.run('await desktop.observe()', signal)
  await assert.rejects(second.run('await pen.start({x:1,y:1})', signal), /drag handle expired/)
  await second.run('await desktop.press("Enter")', signal)
  await second.close()
  environment.dispose()
  await assert.rejects(DesktopCell.open(options, 'disposed', signal), /disposed/)
})

test('old capabilities stay expired even after enumerating the same apps and windows', async t => {
  const environment = new DesktopEnvironment('window')
  t.after(() => environment.dispose())
  const first = await start({ environment }).cell
  t.after(() => first.close())
  await first.run('var [app]=computer.apps(), [w]=computer.windows(), v=w.observe()', signal)
  await first.close()
  const second = await start({ environment }).cell
  t.after(() => second.close())
  await second.run('computer.apps(); computer.windows()[0].observe()', signal)
  await assert.rejects(second.run('app.launch()', signal), /application expired/)
  await assert.rejects(second.run('w.observe()', signal), /window expired/)
  await assert.rejects(second.run('v.press("Tab")', signal), /view expired/)
})

test('desktop mode exposes only the desktop client and clicks in screenshot pixels', async t => {
  const cell = await start({mode:'desktop'}).cell
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  assert.equal((await run('nodeRepl.write(typeof computer)')).content[0].text, 'undefined')
  await assert.rejects(run('await desktop.click({x:25,y:10})'), /new desktop screenshot/)
  const shot = await run('nodeRepl.write(await desktop.observe())')
  assert.deepEqual(shot.content, [
    { type: 'text', text: 'Screenshot: 100 × 50 px' },
    { type: 'image', mediaType: 'image/jpeg', data: 'YWJj' },
    { type: 'text', text: '{"width":100,"height":50}' },
  ])
  await assert.rejects(run('await desktop.click({x:25,y:10,expectApp:"Mail"})'), /accepts x/)
  const desktop = await run('await desktop.press("Win+d"); await desktop.observe()')
  assert.equal(desktop.content[1].type, 'image')
  assert.match(desktop.content.at(-1).text, /desktop press: sent/)
  const launch = await run('var sent=await desktop.doubleClick({x:25,y:10}); if(sent!==undefined)throw Error("expected void"); await desktop.observe()')
  assert.equal(launch.content[1].type, 'image')
  assert.match(launch.content.at(-1).text, /desktop doubleClick: sent/)
})

test('observations wait only for the remaining interval after the latest input, even across runs', async t => {
  let now = 0
  const waits = []
  t.mock.method(performance, 'now', () => now)
  t.mock.method(timers, 'setTimeout', async ms => { waits.push(ms); now += ms })
  const fixture = start({ mode: 'desktop' }, { FIXTURE_PARTIAL_CLICK: '1' })
  const desktop = await fixture.cell
  const capture = t.mock.method(fixture.session, 'captureDesktop')
  t.after(() => desktop.close())
  const run = code => desktop.run(code, signal)
  await run('await desktop.observe(); await desktop.press("Tab")')
  now += 20
  await run('await desktop.type("text"); await desktop.drag([{x:1,y:1},{x:2,y:2}])')
  assert.deepEqual(waits, [])
  now += 35
  await run('await desktop.observe(); await desktop.observe(); await desktop.press("Tab")')
  now += 550
  await run('await desktop.observe()')
  assert.deepEqual(waits, [465])
  await run('await desktop.doubleClick({x:25,y:10})')
  assert.deepEqual(waits, [465, 500])
  await run('await desktop.press("Tab"); await desktop.observe({delay:2000})')
  await run('await desktop.press("Tab"); await desktop.observe({delay:100})')
  await run('await desktop.press("Tab"); await desktop.observe({waitForChange:15000})')
  assert.equal(capture.mock.calls.at(-1).arguments[0].waitForChange, 14500)
  assert.deepEqual(waits.splice(0), [465, 500, 2000, 500, 500])
  await assert.rejects(run('await desktop.observe({delay:10,waitForChange:20})'), /Choose delay/)

  const window = await start().cell
  t.after(() => window.close())
  await window.run('var [w] = await computer.windows(); var v = await w.observe({tree:true})', signal)
  await assert.rejects(window.run('v.type(42)', signal), /not_sent/)
  await window.run('v = await w.observe({tree:true}); v.press("Tab"); await w.observe({tree:true,screenshot:false})', signal)
  assert.deepEqual(waits, [100])
})

test('switching releases the drag, separates previews and guide steps return fresh images', async t => {
  const cell = await start({ mode: 'desktop' }).cell
  t.after(() => cell.close())
  await cell.run('await desktop.observe()', signal)
  const result = await cell.run(`
    var drag = desktop.dragHandle()
    await drag.start({x:1,y:2})
    await desktop.observe({display:2,overview:true})
    await desktop.highlight({x:1,y:2,width:4,height:3})
  `, signal)
  assert.match(result.content[0].text, /display 2 of 3/)
  assert.match(result.content[2].text, /preview only/)
  assert.equal(result.content[3].data, 'ZGVm')
  await assert.rejects(cell.run('await drag.end()', signal), /no longer active/)
  await cell.guide({}, signal)
  const target = { x: 15, y: 12 }
  const clicked = await cell.guide({ target, text: 'Click' }, signal)
  assert.equal(clicked.content.at(-1).type, 'image')
  const timeout = await cell.guide({ target, waitFor: 'confirm' }, signal)
  assert.match(timeout.content[0].text, /timed out/)
  await assert.rejects(cell.run('await desktop.press("Tab")', signal), /read-only/)
})

test('a rejected observation emits no partial caption and blocks input until the next observation', async t => {
  const cell = await start({ mode: 'desktop' }).cell
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  const { content } = await run(`
    for (let i = 0; i < 4; i++) await desktop.observe()
    try { await desktop.observe() } catch (error) { show(error.message) }
  `)
  assert.equal(content.length, 9)
  assert.equal(content.at(-1).text, 'cell image limit reached')
  await assert.rejects(run('await desktop.press("Enter")'), /new desktop screenshot/)
  await run('await desktop.observe(); await desktop.press("Enter")')
})

test('host cursor setting reaches both capture modes and cannot be overridden by model options', async () => {
  for (const mode of ['window', 'desktop']) {
    for (const cursorStyle of [undefined, 'hidden', 'system', 'highlight']) {
      const cell = await start({ mode, cursorStyle }, { FIXTURE_CURSOR_STYLE: cursorStyle ?? 'hidden' }).cell
      try {
        await cell.run(mode === 'desktop' ? 'await desktop.observe()'
          : 'var [w]=await computer.windows();await w.observe()', signal)
        if (mode === 'window') {
          await assert.rejects(cell.run('await w.observe({cursorStyle:"highlight"})', signal), /invalid observe option/)
          await assert.rejects(cell.run('await w.observe({maxWidth:512})', signal), /invalid observe option/)
        }
      } finally { await cell.close() }
    }
  }
})

// Read the fixture's input ledger through a second RPC, independently of the JS return value.
const ledger = async session => {
  const { documentText } = await session.observe({ windowId:'sheet', includeTree:true, includeScreenshot:false })
  return documentText === '0' ? [] : JSON.parse(documentText)
}

test('keyboard, text and paste reach the current focus before the first screenshot', async t => {
  const { cell: opening, session } = start({mode:'desktop'})
  const cell = await opening
  t.after(() => cell.close())
  await cell.run('await desktop.press("Win+r"); await desktop.type("mspaint"); await desktop.paste("文字")', signal)
  assert.deepEqual((await ledger(session)).map(([m,p]) => [m,p.key ?? p.text]), [
    ['desktop_press_key','Win+r'], ['desktop_type_text','mspaint'], ['desktop_paste','文字'],
  ])
})

test('desktop inputs reach the helper with screenshot pixels, wheel units and Unicode intact', async t => {
  const { cell: opening, session } = start({mode:'desktop'})
  const cell = await opening
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  await run('await desktop.observe()')
  await run(`
    await desktop.press('Win+r'); await desktop.type('mspaint')
    await desktop.press('Enter'); await desktop.paste('爱心 ♥')
    await desktop.move({x:12,y:4}); await desktop.scroll({x:25,y:10,deltaY:-240,deltaX:120})
    await desktop.drag([{x:10,y:10},{x:14,y:8},{x:18,y:12}])
    var pen = desktop.dragHandle(); await pen.start({x:23,y:18})
  `)
  await run('await desktop.observe(); await pen.moveTo({x:27,y:14}); await pen.end()')
  assert.deepEqual(await ledger(session), [
    ['desktop_press_key',{key:'Win+r'}], ['desktop_type_text',{text:'mspaint'}], ['desktop_press_key',{key:'Enter'}], ['desktop_paste',{text:'爱心 ♥'}],
    ['desktop_move',{x:12,y:4}], ['desktop_scroll',{x:25,y:10,deltaX:120,deltaY:-240}],
    ['desktop_mouse_down',{x:10,y:10}], ['desktop_move',{x:14,y:8}], ['desktop_move',{x:18,y:12}], ['desktop_mouse_up',{}],
    ['desktop_mouse_down',{x:23,y:18}], ['desktop_move',{x:27,y:14}], ['desktop_mouse_up',{}],
  ])
  await run('await desktop.close(); await desktop.close()')
  await assert.rejects(run('await desktop.observe()'), /closed/i)
})

test('both drag APIs complete a 241-point heart in one cell and return its screenshot', async t => {
  const { cell: opening, session } = start({mode:'desktop'})
  const cell = await opening
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  const path = Array.from({length:241}, (_, i) => {
    const a = i * Math.PI / 120
    return { x:Math.round(50 + 16*Math.sin(a)**3),
      y:Math.round(25 - 13*Math.cos(a) + 5*Math.cos(2*a) + 2*Math.cos(3*a) + Math.cos(4*a)) }
  })
  await run('var path=' + JSON.stringify(path) + '; await desktop.observe()')
  for (const draw of ['await desktop.drag(path)',
    'var h=desktop.dragHandle(); await h.start(path[0]); for (const p of path.slice(1)) await h.moveTo(p); await h.end()']) {
    const result = await run(draw + '; await desktop.observe()')
    assert.equal(result.content.filter(b => b.type === 'image').length, 1)
    assert.match(result.content.at(-1).text, /start: sent\ndesktop moveTo: sent × 240\ndesktop end: sent/)
  }
  const stroke = path.map((p,i) => [i ? 'desktop_move' : 'desktop_mouse_down', p])
  stroke.push(['desktop_mouse_up', {}])
  assert.deepEqual(await ledger(session), [...stroke,...stroke])
})

test('a timed-out desktop input cancels once and the same cell session can observe again', async t => {
  const session = new Session({ binaryPath:process.execPath, args:[helper], requestTimeoutMs:500,
    env:{FIXTURE_STALL_MOVE:'1'} })
  const cell = await DesktopCell.start(session, {mode:'desktop'}, 'timeout', signal)
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  await run('await desktop.observe()')
  const result = await run('await desktop.drag([{x:1,y:1},{x:2,y:2}])')
  assert.match(result.content.at(-1).text, /moveTo: possibly_sent[\s\S]*timed out/)
  await run('await desktop.press("Enter")')
  assert.deepEqual((await ledger(session)).map(([m])=>m), ['desktop_mouse_down','desktop_move','desktop_cancel','desktop_press_key'])
})

test('an uncertain click cancels held input without locking the keyboard or replaying the click', async t => {
  const { cell: opening, session } = start({mode:'desktop'}, { FIXTURE_PARTIAL_CLICK:'1' })
  const cell = await opening
  t.after(() => cell.close())
  const click = 'await desktop.doubleClick({x:25,y:10})'
  await cell.run('await desktop.observe()', signal)
  const result = await cell.run(click + '; await desktop.press("Enter")', signal)
  assert.equal(result.interrupted, true)
  assert.equal(result.content.filter(b => b.type === 'image').length, 1)
  assert.match(result.content.at(-1).text, /doubleClick: possibly_sent/)
  await cell.run('await desktop.press("Shift")', signal)
  assert.deepEqual((await ledger(session)).map(([method]) => method), ['desktop_cancel','desktop_press_key'])
})

test('a failed screenshot blocks input until a successful refresh', async t => {
  const {cell: opening, session} = start({mode:'desktop'}, {FIXTURE_FAILED_REFRESH:'1'})
  const cell = await opening
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  await run('await desktop.observe()')
  await assert.rejects(run('await desktop.observe()'), /capture failed/)
  await assert.rejects(run('await desktop.press("Shift")'), /new desktop screenshot/)
  await assert.rejects(run('await desktop.move({x:1,y:1})'), /new desktop screenshot/)
  await run('await desktop.observe(); await desktop.move({x:1,y:1})')
  assert.deepEqual((await ledger(session)).map(([m]) => m), ['desktop_move'])
})

test('a failed drag releases the held pointer and the handle cannot send a later move', async t => {
  const { cell: opening, session } = start({mode:'desktop'}, { FIXTURE_MOVE_FAILS:'1' })
  const cell = await opening
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  await run('await desktop.observe()')
  await run('var pen=desktop.dragHandle(); await pen.start({x:9,y:9})')
  await assert.rejects(run('await pen.moveTo({x:18,y:13})'), /display changed/)
  await assert.rejects(run('await pen.moveTo({x:19,y:13})'))
  const methods = (await ledger(session)).map(([m]) => m)
  assert.deepEqual(methods.slice(0,2), ['desktop_mouse_down','desktop_move'])
  assert.equal(methods.length, 3)
  assert.ok(['desktop_mouse_up','desktop_cancel'].includes(methods[2]))
})

test('caught JS errors release their drag, while a rejected second handle leaves the owner active', async t => {
  const { cell: opening, session } = start({mode:'desktop'})
  const cell = await opening
  t.after(() => cell.close())
  await cell.run('await desktop.observe()', signal)
  await cell.run(`
    var p = {x:2,y:3}, bad = {x:1n,y:3}, h = desktop.dragHandle()
    await h.start(p)
    try { await desktop.dragHandle().start(p) } catch {}
    await h.moveTo(p)
    try { await h.moveTo(bad) } catch {}
    try { await desktop.drag([p,bad]) } catch {}
    await desktop.press('Shift')
  `, signal)
  assert.deepEqual((await ledger(session)).map(([m]) => m), [
    'desktop_mouse_down','desktop_move','desktop_cancel','desktop_mouse_down','desktop_cancel','desktop_press_key',
  ])
})

test('two windows and JS bindings persist across tool calls; image, dispatch and read-back use the wire', async t => {
  const { cell: opening, session } = start()
  const cell = await opening
  t.after(() => cell.close())
  const run = async code => (await cell.run(code, signal)).content
  assert.equal((await run('nodeRepl.write(typeof desktop)'))[0].text, 'undefined')
  const names = await run('var [sheet, mail] = await computer.windows(); await show([sheet.title, mail.title])')
  assert.match(names[0].text, /sheet.*mail/)
  // Requesting a screenshot of a background window is not evidence of a focus takeover.
  await assert.rejects(() => run('await mail.observe()'), /background window/)
  const view = await run('await mail.activate(); var v = await mail.observe({tree:true})')
  assert.deepEqual(view.filter(b => b.type === 'image'), [{type:'image', mediaType:'image/png', data:'Y3Vh'}])
  const result = await run('await v.click({x:5,y:2}); var after = await mail.observe({tree:true}); show(after)')
  assert.equal(JSON.parse(result.find(b => b.type === 'text').text).documentText, '1')
  assert.equal(result.filter(b => b.type === 'image').length, 1)
  assert.match(result.at(-1).text, /click: sent/)
  await assert.rejects(() => run('await after.click({element:"entry"}); throw Error("later line failed")'),
    error => /later line failed/.test(error.message) && /click: sent/.test(error.message))
  await assert.rejects(() => run('await after.click({element:"entry"})'), /click: not_sent/)
  const treeOnly = await run('show((await mail.observe({tree:true,screenshot:false})).documentText)')
  assert.deepEqual(treeOnly, [{type:'text',text:'2'}])
  // Simulate a user changing focus between cells without changing the host's recorded foreground.
  await session.activateWindow('sheet')
  await assert.rejects(() => run('await mail.activate()'), /foreground changed/)
  assert.equal((await session.listWindows()).find(w => w.focused).windowId, 'sheet')
  await session.activateWindow('mail')
  await run('await computer.windows()')
  await assert.rejects(() => run('await sheet.activate()'), /foreground changed/)
})

test('a window click hands off to the verified destination window', async t => {
  const cell = await start().cell
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  const result = await run(`var [,mail] = await computer.windows(); await mail.activate()
    var view = await mail.observe()
    var sent = await view.click({x:5,y:2,clickCount:2,expectApp:'Sheet'})
    var next = (await computer.windows()).find(w=>w.windowId===sent.handoffWindowId)
    var after = await next.observe({tree:true}); await after.click({element:'entry'})`)
  assert.match(result.content.at(-1).text, /verified foreground: sheet\nclick: sent/)
})

test('the catalog exposes actionable windows of a running app without launching it', async t => {
  const {cell:opening, session} = start()
  const cell = await opening
  t.after(() => cell.close())
  const result = await cell.run(`var apps = await computer.apps()
    var office = apps.find(a => a.id === 'Fixture.Office')
    var win = office.windows.find(w => w.title === 'mail')
    await win.activate(); var view = await win.observe({tree:true}); await view.type('draft')`, signal)
  assert.equal(result.content.filter(b => b.type === 'image').length, 1)
  assert.deepEqual((await ledger(session)).map(([m,p]) => [m,p.text]), [['view_type','draft']])
})

test('a listed app launches by its catalog ID and its new window accepts input', async t => {
  const {cell:opening, session} = start()
  const cell = await opening
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  const catalog = await run('var app = (await computer.apps()).find(a => a.displayName === "Paint"); nodeRepl.write(app.windows.length)')
  assert.equal(catalog.content[0].text, '0')
  await run('await app.launch()')
  assert.equal((await run('var refresh = async () => (await computer.apps()).find(a => a.id === app.id); nodeRepl.write((await refresh()).windows.length)')).content[0].text, '0')
  const opened = await run('var [win] = (await refresh()).windows; var view = await win.observe({tree:true}); nodeRepl.write(win.windowId)')
  assert.equal(opened.content.find(b => b.type === 'text').text, 'paint')
  await run('await view.type("hello")')
  assert.deepEqual((await ledger(session)).map(([method,p]) => [method,p.app ?? p.text,p.expectedForeground]), [
    ['launch_app','Fixture.Paint','sheet'], ['view_type','hello',undefined],
  ])
})

test('launch does not hand off input to a different executable with the same filename', async t => {
  const {cell:opening, session} = start({}, {FIXTURE_PAINT_PATH:'D:\\other\\paint.exe'})
  const cell = await opening
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  await run('var [app] = await computer.apps(); await app.launch(); await computer.windows()')
  await assert.rejects(run('var win = (await computer.windows()).find(w=>w.focused); await (await win.observe({tree:true})).type("hello")'), /only read back/)
  assert.deepEqual((await ledger(session)).map(([method]) => method), ['launch_app'])
})

test('launch respects an empty foreground observed before another window took focus', async t => {
  const {cell:opening, session} = start({}, {FIXTURE_NO_FOREGROUND:'1'})
  const cell = await opening
  t.after(() => cell.close())
  await cell.run('var [app] = await computer.apps()', signal)
  await session.activateWindow('sheet')
  await assert.rejects(cell.run('await app.launch()', signal), /launch: not_sent/)
  assert.equal((await session.listWindows()).find(w => w.focused)?.windowId, 'sheet')
})

test('read-only, old helpers, and closed cells cannot dispatch', async t => {
  const unfocused = await start({}, { FIXTURE_NO_FOREGROUND: '1' }).cell
  t.after(() => unfocused.close())
  await assert.rejects(unfocused.run('var [w] = await computer.windows(); w.activate()', signal), /only read back/)
  await assert.rejects(start({}, { FIXTURE_NO_LEASE: '1' }).cell, /desktopLease/)
  await assert.rejects(start({}, { FIXTURE_OLD_ACTIONS: '1' }).cell, /observedActions/)
  await assert.rejects(start({mode:'desktop'}, { FIXTURE_LEGACY_DESKTOP: '1' }).cell, /desktopScreenshotPixels/)
  const cell = await start({ enableWrites: false }).cell
  t.after(() => cell.close())
  await cell.run('var [w] = await computer.windows(); var v = await w.observe({tree:true}); var [app] = await computer.apps()', signal)
  for (const code of ['await app.launch()', 'await w.activate()', 'await v.click({element:"entry"})', 'v.type("x")',
    'v.press("Enter")', 'v.scroll({x:1,y:2,deltaX:0,deltaY:-1})', 'v.drag([{x:1,y:2},{x:3,y:4}])']) {
    await assert.rejects(cell.run(code, signal), /writes are disabled/)
  }
  const desktop = await start({mode:'desktop', enableWrites:false}).cell
  t.after(() => desktop.close())
  await desktop.run('await desktop.observe()', signal)
  for (const code of ['await desktop.press("Win+r")', 'await desktop.type("mspaint")',
    'await desktop.paste("paint")', 'await desktop.drag([{x:1,y:1},{x:2,y:2}])',
    'await desktop.dragHandle().start({x:1,y:1})']) {
    await assert.rejects(desktop.run(code, signal), /writes are disabled/)
  }
  await cell.close()
  await assert.rejects(async () => cell.run('await v.click({element:"entry"})', signal), /closed/)
})

test('JS view actions bind keyboard and pointer input to observations and read back the wire ledger', async t => {
  const cell = await start().cell
  t.after(() => cell.close())
  const run = async code => (await cell.run(code, signal)).content.at(-1).text
  await run('const [target] = await computer.windows(); const fresh = () => target.observe({tree:true}); let v = await fresh()')
  for (const bad of ['v.type(42)', 'v.scroll({x:2,y:3,deltaY:"1",deltaX:0})',
    'v.click({element:"entry",x:1})', 'v.drag(Array(257).fill({x:1,y:1}))']) {
    await assert.rejects(() => run(bad), /not_sent/)
  }
  assert.equal(await run('v.type("报销 42")'), 'type: sent')
  await assert.rejects(() => run('v.press("Tab")'), /not_sent/)
  assert.equal(await run('v = await fresh(); v.press("Tab")'), 'press: sent')
  assert.equal(await run('v = await fresh(); v.scroll({x:2,y:3,deltaX:0,deltaY:-1})'), 'scroll: sent')
  assert.equal(await run('v = await fresh(); v.drag([{x:1,y:2},{x:6,y:4}])'), 'drag: sent')
  const ledger = JSON.parse(await run('show((await fresh()).documentText)'))
  assert.deepEqual(ledger, [
    ['view_type', { observationId:'v', text:'报销 42' }],
    ['view_press', { observationId:'v', key:'Tab' }],
    ['view_scroll', { observationId:'v', screenshotId:'frame', point:{x:2,y:3}, deltaX:0, deltaY:-1 }],
    ['view_drag', { observationId:'v', screenshotId:'frame', path:[{x:1,y:2},{x:6,y:4}] }],
  ])
})

test('same-window keyboard takeover leaves the turn read-only across cells', async t => {
  const cell = await start({}, { FIXTURE_KEYBOARD_FOCUS_CHANGED: '1' }).cell
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  await run('var [w] = await computer.windows(); var inspect = () => w.observe({tree:true}); var v = await inspect()')
  await assert.rejects(() => run('v.type("x")'), /type: not_sent/)
  assert.equal((await run('v = await inspect(); show(v.documentText)')).content.at(-1).text, '0')
  await assert.rejects(() => run('v.click({element:"entry"})'), /only read back/)
  await assert.rejects(() => run('w.activate()'), /only read back/)
})

test('explicit host approval covers window operations while keeping helper denials', async t => {
  for (const defaultAppAccess of ['approve', 'deny']) {
    const session = new Session({ binaryPath: process.execPath, args:[helper] })
    const policy = { defaultAppAccess, aumids:{deny:['blocked.exe']}, allowBrowserAndComputerUse:false }
    await session.setPolicy(policy)
    const cell = await DesktopCell.start(session, {acceptDefaultApproval:true}, 'fixture', new AbortController().signal)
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
  for (const rule of [{aumids:{deny:['blocked']}}, {browserUrlPolicy:{default:'deny'}}, {defaultAppAccess:'approve'}]) {
    const session = new Session({ binaryPath: process.execPath, args:[helper] })
    try {
      await session.setPolicy({defaultAppAccess:'allow', ...rule})
      await assert.rejects(DesktopCell.start(session, {mode:'desktop'}, 'fixture', new AbortController().signal), /policy|unrestricted/i)
    } finally { await session.dispose() }
  }
})

test('a new cell preserves the helper approval policy by default', async t => {
  const session = new Session({ binaryPath: process.execPath, args: [helper] })
  await session.setPolicy({ defaultAppAccess: 'approve' })
  const signal = new AbortController().signal
  const cell = await DesktopCell.start(session, {}, 'fixture', signal)
  t.after(() => cell.close())
  assert.equal((await session.getPolicy()).policy.defaultAppAccess, 'approve')
  await assert.rejects(cell.run('var [,mail]=await computer.windows(); await mail.activate()', signal), /approval/i)
})

test('a screenshot pauses new clicks and drags even if the script catches the interruption', async t => {
  const { cell: opening, session } = start({ mode: 'desktop' })
  const cell = await opening
  t.after(() => cell.close())
  for (const action of ['click({x:1,y:2})', 'doubleClick({x:1,y:2})', 'drag([{x:1,y:2},{x:2,y:3}])']) {
    const result = await cell.run(`await desktop.observe(); try { await desktop.${action} } catch {} await desktop.press("Enter")`, signal)
    assert.equal(result.interrupted, true)
    assert.equal(result.content.filter(b => b.type === 'image').length, 1)
    assert.match(result.content.at(-1).text, /not_sent/)
  }
  assert.deepEqual(await ledger(session), [])
  await assert.rejects(cell.run('await desktop.observe(); throw Error("failed")', signal), /Screenshot not delivered/)
  await assert.rejects(cell.run('await desktop.click({x:1,y:2})', signal), /read-only/)
})

test('desktop focus changes and uncertain typing stop the script and return a fresh image', async t => {
  for (const kind of ['foreground_changed', 'keyboard_focus_changed', 'input_outcome_unknown']) {
    const { cell: opening, session } = start({ mode: 'desktop' }, {
      FIXTURE_INTERRUPT_METHOD: 'desktop_type_text', FIXTURE_INTERRUPT_KIND: kind,
    })
    const cell = await opening
    t.after(() => cell.close())
    const run = code => cell.run(code, signal)
    await run('await desktop.observe()')
    const result = await run('await desktop.press("Win"); try { await desktop.type("paint") } catch {} await desktop.press("Enter")')
    assert.equal(result.content.filter(b => b.type === 'image').length, 1)
    const status = kind === 'input_outcome_unknown' ? 'possibly_sent' : 'not_sent'
    assert.ok(result.content.at(-1).text.includes('press: sent\ndesktop type: ' + status))
    await run('await desktop.type("new")')
    assert.deepEqual((await ledger(session)).filter(([m]) => m !== 'desktop_cancel'), [
      ['desktop_press_key', { key: 'Win' }], ['desktop_type_text', { text: 'new' }],
    ])
  }
})

test('a failed target refresh retains partial receipts and requires read-only recovery', async t => {
  const cell = await start({ mode: 'desktop' }, {
    FIXTURE_INTERRUPT_METHOD: 'desktop_click', FIXTURE_INTERRUPT_KIND: 'observation_invalidated', FIXTURE_FAILED_REFRESH: '1',
  }).cell
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  await run('await desktop.observe()')
  await assert.rejects(run('await desktop.press("Tab"); await desktop.click({x:25,y:10})'), error => {
    assert.match(error.message, /press: sent[\s\S]*click: not_sent[\s\S]*capture failed/)
    assert.doesNotMatch(error.message, /Inspect the screenshot/)
    return true
  })
  await assert.rejects(run('await desktop.press("Enter")'), /read-only/)
  await run('await desktop.observe()')
  assert.equal((await run('await desktop.press("Tab")')).sentClickOrKey, true)
})

test('pointer interruption survives guest catch and requires a separate successful observation', async t => {
  const cell = await start({ mode: 'desktop' }, {
    FIXTURE_INTERRUPT_METHOD: 'desktop_type_text', FIXTURE_INTERRUPT_KIND: 'pointer_moved',
  }).cell
  t.after(() => cell.close())
  const run = code => cell.run(code, signal)
  await assert.rejects(run(`
    await desktop.observe()
    await desktop.press('Tab')
    try { await desktop.type('abc') } catch {}
    try { await desktop.observe(); await desktop.press('Enter') } catch {}
  `), /pointer_moved[\s\S]*press: sent[\s\S]*type: possibly_sent/)
  assert.equal(cell.inputInterruption, 'pointer_moved')
  await assert.rejects(run("await desktop.press('Enter')"), /read-only/)
  const result = await run("await desktop.observe(); await desktop.press('Enter')")
  assert.equal(result.content.filter(b => b.type === 'image').length, 1)
  assert.match(result.content.at(-1).text, /press: not_sent/)
  assert.equal(cell.inputInterruption, undefined)
  await run("await desktop.press('Tab')")
})

test('user takeover during window observation blocks all further calls on this cell', async t => {
  const cell = await start({}, {
    FIXTURE_INTERRUPT_METHOD: 'observe', FIXTURE_INTERRUPT_KIND: 'user_takeover',
  }).cell
  t.after(() => cell.close())
  await assert.rejects(cell.run('var [w] = await computer.windows(); try { await w.observe() } catch {}', signal), /User took control/)
  assert.equal(cell.inputInterruption, 'user_takeover')
  await assert.rejects(cell.run('await w.activate()', signal), /User took control/)
})
