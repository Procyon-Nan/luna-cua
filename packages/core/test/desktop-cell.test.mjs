import assert from 'node:assert/strict'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { DesktopCell } from '../lib/chatluna/desktop-cell.js'
import { Session } from '../lib/session.js'

const helper = fileURLToPath(new URL('./click-helper.mjs', import.meta.url))
const signal = new AbortController().signal
const start = (config = {}, env) => {
  const session = new Session({ binaryPath: process.execPath, args: [helper], env })
  return { session, cell: DesktopCell.start(session, config, 'fixture', signal) }
}

test('desktop icon references expire; only verified launches can continue in the destination', async t => {
  for (const verified of [true, false]) {
    const cell = await start({}, verified ? {} : { FIXTURE_UNVERIFIED_HANDOFF:'1' }).cell
    t.after(() => cell.close())
    const run = code => cell.run(code, signal)
    await run('var first = await computer.desktop()')
    await assert.rejects(() => run('first.open(first.icons[0].id)'), /show the desktop/)
    await run('await computer.showDesktop(); var d = await computer.desktop()')
    await assert.rejects(() => run('first.open(first.icons[0].id)'), /expired/)
    const opened = await run(`
      var r = await d.open(d.icons[0].id);
      var wins = await computer.windows(), mail = wins.find(w => w.windowId === r.handoffWindowId && w.focused);
      if (mail) { var v = await mail.observe(); show(v) } else show(wins);
    `)
    assert.equal(opened.content.filter(b => b.type === 'file').length, verified ? 1 : 0)
    if (verified) assert.equal(JSON.parse(opened.content[0].text).window.windowId, 'mail')
    await assert.rejects(() => run('d.open(d.icons[0].id)'), /expired/)
    if (verified) {
      const terminal = await run('await v.click({x:5,y:2,clickCount:2,expectApp:"Sheet"})')
      assert.deepEqual(terminal.content, [{ type:'text', text:'click: sent; verified foreground: sheet' }])
    } else {
      await assert.rejects(() => run('(await computer.windows()).find(w => w.focused).activate()'), /only read back/)
    }
    await cell.close()
  }
})

test('two windows and JS bindings persist across tool calls; image, dispatch and read-back use the wire', async t => {
  const { cell: opening, session } = start()
  const cell = await opening
  t.after(() => cell.close())
  const run = async code => (await cell.run(code, signal)).content
  const names = await run('var [sheet, mail] = await computer.windows(); await show([sheet.title, mail.title])')
  assert.match(names[0].text, /sheet.*mail/)
  // Requesting a screenshot of a background window is not evidence of a focus takeover.
  await assert.rejects(() => run('await mail.observe()'), /background window/)
  const view = await run('await mail.activate(); var v = await mail.observe({tree:true}); await show(v)')
  assert(!JSON.stringify(view.filter(b => b.type === 'text')).includes('Y3Vh'))
  assert.deepEqual(view.find(b => b.type === 'file'), {type:'file', mediaType:'image/png', data:{type:'data', data:'Y3Vh'}})
  const result = await run('await v.click({x:5,y:2}); var after = await mail.observe({tree:true}); show(after)')
  assert.equal(JSON.parse(result[0].text).documentText, '1')
  assert.equal(result.filter(b => b.type === 'file').length, 1)
  assert.match(result.at(-1).text, /click: sent/)
  await assert.rejects(() => run('await after.click({element:"entry"}); throw Error("later line failed")'),
    error => /later line failed/.test(error.message) && /click: sent/.test(error.message))
  await assert.rejects(() => run('await after.click({element:"entry"})'), /click: not_sent/)
  assert.equal((await run('show((await mail.observe({tree:true})).documentText)'))[0].text, '2')
  // Simulate a user changing focus between cells without changing the host's recorded foreground.
  await session.activateWindow('sheet')
  await assert.rejects(() => run('await mail.activate()'), /foreground changed/)
  assert.equal((await session.listWindows()).find(w => w.focused).windowId, 'sheet')
  await session.activateWindow('mail')
  await run('await computer.windows()')
  await assert.rejects(() => run('await sheet.activate()'), /foreground changed/)
})

test('read-only, old helpers, and closed cells cannot dispatch', async t => {
  const unfocused = await start({}, { FIXTURE_NO_FOREGROUND: '1' }).cell
  t.after(() => unfocused.close())
  await assert.rejects(unfocused.run('var [w] = await computer.windows(); w.activate()', signal), /only read back/)
  await assert.rejects(start({}, { FIXTURE_NO_LEASE: '1' }).cell, /desktopLease/)
  await assert.rejects(start({}, { FIXTURE_OLD_ACTIONS: '1' }).cell, /observedActions/)
  const cell = await start({ enableWrites: false }).cell
  t.after(() => cell.close())
  await cell.run('var [w] = await computer.windows(); var v = await w.observe({tree:true})', signal)
  for (const code of ['await w.activate()', 'await v.click({element:"entry"})', 'v.type("x")',
    'v.press("Enter")', 'v.scroll({x:1,y:2,deltaX:0,deltaY:-1})', 'v.drag([{x:1,y:2},{x:3,y:4}])']) {
    await assert.rejects(async () => cell.run(code, signal), /writes are disabled/)
  }
  await cell.close()
  await assert.rejects(async () => cell.run('await v.click({element:"entry"})', signal), /closed/)
})

test('JS view actions bind keyboard and pointer input to observations and read back the wire ledger', async t => {
  const cell = await start().cell
  t.after(() => cell.close())
  const run = async code => (await cell.run(code, signal)).content[0].text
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
  assert.equal((await run('v = await inspect(); show(v.documentText)')).content[0].text, '0')
  await assert.rejects(() => run('v.click({element:"entry"})'), /only read back/)
  await assert.rejects(() => run('w.activate()'), /only read back/)
})
