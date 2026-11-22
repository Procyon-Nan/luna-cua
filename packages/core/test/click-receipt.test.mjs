import assert from 'node:assert/strict'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { ClickFailure, Session } from '../lib/session.js'

function open(env = {}) {
  return new Session({
    binaryPath: process.execPath,
    args: [fileURLToPath(new URL('./click-helper.mjs', import.meta.url))],
    requestTimeoutMs: 600,
    env,
  })
}
const click = (session, elementId) =>
  session.click({ observationId: 'obs-1', elementId })
const outcome = (expected) =>
  (error) => error instanceof ClickFailure && error.dispatched === expected

test('window SDK: bind image and element to their source; invalidate on focus change and turn end', async t => {
  const session = open()
  t.after(() => session.dispose())
  await session.start('fixture')
  const [sheet, mail] = await session.windows()
  const view = await sheet.observe({ tree: true })
  await assert.rejects(view.click({ x: 10, y: 0 }), outcome('not_sent'))
  // Editing display metadata cannot redirect the click.
  view.observation.screenshots[0].id = 'wrong-frame'
  assert.equal((await view.click({ x: 5, y: 2 })).dispatched, 'sent')
  await assert.rejects(view.click({ x: 5, y: 2 }), outcome('not_sent'))
  const next = await sheet.observe({ tree: true, screenshot: false })
  await mail.activate()
  await assert.rejects(next.click({ element: 'entry' }), outcome('not_sent'))
  const mailView = await mail.observe({ tree: true, screenshot: false })
  assert.equal((await mailView.click({ element: 'entry' })).dispatched, 'sent')
  assert.equal((await mail.observe()).observation.documentText, '2')
  await session.endTurn()
  await assert.rejects(sheet.observe(), /active session or turn/)
  await assert.rejects(session.windows(), /active session or turn/)
})

test('reject an incompatible helper before sending the click', async (t) => {
  const session = open({ FIXTURE_PROTOCOL: '1' })
  t.after(() => session.dispose())
  await assert.rejects(click(session, 'entry'), outcome('not_sent'))
  await assert.rejects(session.desktopPressKey({key: 'Return'}), /incompatible luna-cua helper/)
})

test('raw input invalidates existing views, and later activation cannot overtake a click', async t => {
  const session = open()
  t.after(() => session.dispose())
  await session.start('fixture')
  const [sheet, mail] = await session.windows()
  const view = await sheet.observe({ tree: true })
  await session.pressKey({ observationId: 'v', key: 'Tab' })
  await assert.rejects(view.click({element: 'entry'}), outcome('not_sent'))
  const next = await sheet.observe({ tree: true })
  const [receipt] = await Promise.all([next.click({element: 'entry'}), mail.activate()])
  assert.equal(receipt.dispatched, 'sent')
})

test('report explicit preflight rejection and preserve its diagnostic', async (t) => {
  const session = open()
  t.after(() => session.dispose())
  await assert.rejects(click(session, 'stale'), (error) =>
    outcome('not_sent')(error) && error instanceof ClickFailure && error.code === -32008)
  assert.equal((await session.observe({ windowId: 'sheet' })).documentText, '0')
})

test('pass through acknowledged complete and partial dispatch', async (t) => {
  const session = open()
  t.after(() => session.dispose())
  assert.equal((await click(session, 'entry')).dispatched, 'sent')
  assert.equal((await click(session, 'partial')).dispatched, 'possibly_sent')
})

test('lost acknowledgement: read back the single original write', async (t) => {
  const session = open()
  t.after(() => session.dispose())
  await assert.rejects(click(session, 'drop-ack'), outcome('possibly_sent'))
  assert.equal((await session.observe({ windowId: 'sheet' })).documentText, '1')
})

test('uncertain on invalid receipt, unknown helper error and in-flight disconnect', async (t) => {
  const session = open()
  t.after(() => session.dispose())
  for (const id of ['malformed', 'unclassified', 'close']) {
    await assert.rejects(click(session, id), outcome('possibly_sent'))
  }
  await assert.rejects(click(session, 'after-close'), outcome('not_sent'))
})

test('invalid protocol frame closes the helper with an uncertain click outcome', async t => {
  const session = open()
  t.after(() => session.dispose())
  await assert.rejects(click(session, 'non-object'), outcome('possibly_sent'))
  assert.equal(session.alive, false)
  await assert.rejects(click(session, 'after-close'), outcome('not_sent'))
})
