import assert from 'node:assert/strict'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { ActionFailure, Session, Transport } from '../lib/index.js'

async function start(t, env) {
  const session = new Session({ binaryPath:process.execPath, args:[fileURLToPath(new URL('./click-helper.mjs', import.meta.url))], env })
  t.after(() => session.dispose())
  await session.start('view-actions')
  return { session, window:(await session.windows())[0] }
}

const refused = error => error instanceof ActionFailure && error.dispatched === 'not_sent'

test('Session builds media URLs from a single payload across pipe chunks', async t => {
  const { session, window } = await start(t)
  const audio = await session.stopAudioRecording()
  assert.equal(audio.dataUrl, 'data:audio/wav;base64,' + Buffer.alloc(128 * 1024, 42).toString('base64'))
  const [shot] = (await window.observe()).observation.screenshots
  assert.equal(shot.url, 'data:image/png;base64,Y3Vh')
})

test('a helper without handoff support must not receive a launch click', async t => {
  const { window } = await start(t, { FIXTURE_OLD_ACTIONS:'1' })
  const view = await window.observe({ tree:true })
  await assert.rejects(view.click({ element:'entry', clickCount:2, expectApp:'Ledger' }), refused)
  assert.equal((await window.observe()).observation.documentText, '0')
})

test('pointer paths use only the original screenshot geometry; legacy helpers never receive new actions', async t => {
  const { window } = await start(t)
  const tree = await window.observe({ tree:true, screenshot:false })
  await assert.rejects(tree.scroll({ x:1, y:1, deltaX:0, deltaY:1 }), refused)
  const view = await window.observe()
  Object.assign(view.observation.screenshots[0], { id:'replaced', width:100 })
  await assert.rejects(view.drag([{x:0,y:0},{x:10,y:0}]), refused)
  const path = [{x:1,y:0},{x:9,y:4}]
  assert.equal((await view.drag(path)).dispatched, 'sent')
  await assert.rejects(view.press('Tab'), refused)
  assert.deepEqual(JSON.parse((await window.observe()).observation.documentText), [
    ['view_drag', { observationId:'v', screenshotId:'frame', path }],
  ])
  const { window: legacy } = await start(t, { FIXTURE_OLD_ACTIONS:'1' })
  await assert.rejects((await legacy.observe({tree:true})).type('do not send'), refused)
  assert.equal((await legacy.observe()).observation.documentText, '0')
})

test('lost keyboard acknowledgement invalidates the view without replaying input', async t => {
  const { window } = await start(t)
  const original = Transport.prototype.request
  t.mock.method(Transport.prototype, 'request', async function(method, ...args) {
    const value = await original.call(this, method, ...args)
    if (method === 'view_type') throw new Error('acknowledgement lost after dispatch')
    return value
  })
  const view = await window.observe({ tree:true })
  await assert.rejects(view.type('原稿'), error => error instanceof ActionFailure && error.dispatched === 'possibly_sent')
  await assert.rejects(view.type('原稿'), refused)
  assert.deepEqual(JSON.parse((await window.observe()).observation.documentText), [
    ['view_type', { observationId:'v', text:'原稿' }],
  ])
})
