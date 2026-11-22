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
  const result = await run('await v.click({element:"entry"}); var after = await mail.observe({tree:true}); await show(after.documentText)')
  assert.equal(result[0].text, '1')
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
  await assert.rejects(start({}, { FIXTURE_NO_LEASE: '1' }).cell, /desktopLease/)
  const cell = await start({ enableWrites: false }).cell
  t.after(() => cell.close())
  await cell.run('var [w] = await computer.windows(); var v = await w.observe({tree:true})', signal)
  for (const code of ['await w.activate()', 'await v.click({element:"entry"})']) {
    await assert.rejects(async () => cell.run(code, signal), /writes are disabled/)
  }
  await cell.close()
  await assert.rejects(async () => cell.run('await v.click({element:"entry"})', signal), /closed/)
})
