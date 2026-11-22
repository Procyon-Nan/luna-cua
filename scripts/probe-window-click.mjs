// Windows test desktop only. Start with: node scripts/probe-window-click.mjs --help
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'

function targetWindow(windows, title, pid) {
  const matches = windows.filter(w => w.title === title && w.windowId.endsWith('@' + pid))
  assert.equal(matches.length, 1, 'expected exactly one test window with this title and process')
  return matches[0]
}

function oneControl(view, name) {
  const matches = Object.entries(view.elements).filter(([, el]) => el.name === name)
  assert.equal(matches.length, 1, 'expected one fixture control: ' + name)
  return matches[0]
}

function imagePoint(shot, bounds) {
  for (const n of [shot.width, shot.height, shot.sourceWidth, shot.sourceHeight,
                   bounds.width, bounds.height]) assert.ok(Number.isFinite(n) && n > 0)
  const x = Math.floor((bounds.x + bounds.width / 2 - shot.originX) * shot.width / shot.sourceWidth)
  const y = Math.floor((bounds.y + bounds.height / 2 - shot.originY) * shot.height / shot.sourceHeight)
  assert.ok(x >= 0 && x < shot.width && y >= 0 && y < shot.height, 'control outside captured pixels')
  return { x, y }
}

async function interactive(actions) {
  assert.equal(process.platform, 'win32')
  const { Session, resolveHelperPath, ErrorCode } = await import('../packages/core/lib/index.js')
  const id = randomUUID()
  const title = 'luna-cua register ' + id
  const script = fileURLToPath(new URL('./window-register.ps1', import.meta.url))
  const fixture = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-Sta', '-File', script, id], {
    windowsHide: true, stdio: ['ignore', 'pipe', 'inherit'],
  })
  const lines = createInterface({ input: fixture.stdout })
  const ledger = [], inputs = []
  lines.on('line', line => {
    if (line.startsWith('ledger ')) ledger.push(line)
    else inputs.push(line)
  })
  let session
  try {
    await once(fixture, 'spawn')
    session = new Session({ binaryPath: resolveHelperPath(), parentPid: process.pid })
    await session.start(id)
    const deadline = Date.now() + 12_000
    let windows
    do {
      assert.equal(fixture.exitCode, null, 'fixture exited before ready')
      windows = await session.windows()
      if (windows.some(w => w.title === title)) break
      await delay(100)
    } while (Date.now() < deadline)
    const target = targetWindow(windows, title, fixture.pid)
    const requireForeground = async () => {
      const current = targetWindow(await session.listWindows(), title, fixture.pid)
      assert.equal(current.windowId, target.windowId, 'fixture was replaced')
      assert.equal(current.focused, true, 'fixture lost focus; input stopped')
    }
    await session.setPolicy({ defaultAppAccess: 'deny', aumids: { allow: [target.app] } })
    const observe = (screenshot = false) => target.observe({ tree: true, screenshot, maxWidth: 320 })
    const frame = await observe(true)
    oneControl(frame.observation, 'Registered: 0')
    const [, button] = oneControl(frame.observation, 'Register LF-204')
    const shot = frame.observation.screenshots?.[0]
    assert.ok(shot && shot.width < shot.sourceWidth, 'test requires a downscaled screenshot')
    const point = imagePoint(shot, button.bounds)
    await requireForeground()
    const receipt = await frame.click(point)
    assert.equal(receipt.dispatched, 'sent')
    // Read from the real UIA tree instead of treating the OS receipt as completion.
    const end = Date.now() + 3000
    let after
    do {
      after = (await observe()).observation
      if (Object.values(after.elements).some(el => el.name === 'Registered: 1')) break
      await delay(50)
    } while (Date.now() < end)
    oneControl(after, 'Registered: 1')
    await requireForeground()
    await assert.rejects(frame.click(point), { dispatched: 'not_sent' })
    await assert.rejects(session.click({
      observationId: frame.observation.observationId, screenshotId: shot.id, point,
    }), { code: ErrorCode.ObservationStale, dispatched: 'not_sent' })
    oneControl((await observe()).observation, 'Registered: 1')
    assert.deepEqual(ledger, ['ledger 1'], 'duplicate or missing registration')
    console.log('PASS: scaled image click, UIA readback, one application event, stale click refused')
    if (actions) {
      const caps = await session.capabilities()
      assert.equal(caps.observedActions, true, 'rebuild helper before running the actions probe')
      const focus = async name => {
        const view = await observe(true)
        const [, control] = oneControl(view.observation, name)
        await requireForeground()
        assert.equal((await view.click(imagePoint(view.observation.screenshots[0], control.bounds))).dispatched, 'sent')
      }
      const expectEvent = async expected => {
        const end = Date.now() + 3000
        while (!inputs.includes(expected) && Date.now() < end) await delay(25)
        assert.equal(inputs.filter(e => e === expected).length, 1, 'expected one fixture event: ' + expected)
      }
      await focus('Draft reference')
      const draft = 'LF-204'
      const edit = await observe()
      assert.deepEqual(edit.observation.keyboard, {
        element: oneControl(edit.observation, 'Draft reference')[0], canType: true,
      }, 'type only into the fixture draft')
      await requireForeground()
      assert.equal((await edit.type(draft)).dispatched, 'sent')
      const afterType = await observe()
      assert.equal(oneControl(afterType.observation, 'Draft reference')[1].value, draft)
      await requireForeground()
      assert.equal((await afterType.press('End')).dispatched, 'sent')
      await expectEvent('key End')
      await focus('Pointer surface')
      const surface = async () => {
        const view = await observe(true)
        const [, control] = oneControl(view.observation, 'Pointer surface')
        return { view, center: imagePoint(view.observation.screenshots[0], control.bounds) }
      }
      const wheel = await surface()
      await requireForeground()
      assert.equal((await wheel.view.scroll({ ...wheel.center, deltaX: 0, deltaY: 1 })).dispatched, 'sent')
      await expectEvent('wheel -120')
      const { view, center: { x, y } } = await surface()
      await requireForeground()
      assert.equal((await view.drag([{x:x-12,y},{x,y},{x:x+12,y}])).dispatched, 'sent')
      await expectEvent('drag right')
      assert.equal(oneControl((await observe()).observation, 'Draft reference')[1].value, draft)
      console.log('PASS: four window actions with UIA text readback and native fixture events')
    }
  } finally {
    try {
      if (session) await session.dispose()
    } finally {
      lines.close()
      fixture.kill()
    }
  }
}

if (['--interactive', '--actions'].includes(process.argv[2]) && process.argv.length === 3) {
  await interactive(process.argv[2] === '--actions')
} else if (process.argv[2] === '--check' && process.argv.length === 3) {
  // Verify targeting and the expected image pixel independently of the helper's conversion.
  const window = { windowId: 'win32:0x1234@12', title: 'fixture' }
  assert.equal(targetWindow([{ ...window, windowId: 'other@13' }, window], 'fixture', 12), window)
  assert.throws(() => targetWindow([window, window], 'fixture', 12))
  assert.throws(() => targetWindow([window], 'fixture', 1))
  const shot = { originX: -800, originY: 200, sourceWidth: 800, sourceHeight: 400, width: 320, height: 160 }
  assert.deepEqual(imagePoint(shot, { x: -230, y: 445, width: 60, height: 30 }), { x: 240, y: 104 })
  assert.throws(() => imagePoint(shot, { x: 0, y: 0, width: 2, height: 2 }))
  console.log('PASS: fixture target and scaled-pixel checks (offline, no desktop input)')
} else {
  console.log('Usage: node scripts/probe-window-click.mjs --check | --interactive | --actions\n' +
    '  --check: offline checks; no window opened.\n' +
    '  --interactive: run only on a dedicated interactive Windows test desktop.\n' +
    '  Build packages/core and set LUNA_HELPER_BIN to the newly built helper first.\n' +
    '  Opens its own WinForms window, clicks its registration button and checks the ledger.\n' +
    '  --actions: additionally type, press End, scroll and drag inside the fixture on that test desktop.')
  if (process.argv[2] !== '--help') process.exitCode = 2
}
