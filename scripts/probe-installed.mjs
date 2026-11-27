// Copy into a clean consumer project so every import resolves from the installation under test.
import assert from 'node:assert/strict'
import { realpathSync } from 'node:fs'
import { dirname, join, isAbsolute, relative, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'
import { Session, findHelperPath, resolveHelperPath } from '@lunacua/core'
import { DesktopCell } from '@lunacua/core/runtime'

assert.equal(process.platform + '-' + process.arch, 'win32-x64')
assert.ok(!process.env.LUNA_HELPER_BIN && !process.env.NODE_PATH, 'unset development overrides for this probe')
const helper = resolveHelperPath()
const installed = realpathSync(fileURLToPath(new URL('./node_modules/', import.meta.url)))
for (const path of [fileURLToPath(import.meta.resolve('@lunacua/core')), helper, join(dirname(helper), 'lunacua-overlay.exe')]) {
  const rel = relative(installed, realpathSync(path))
  assert.ok(!isAbsolute(rel) && !rel.startsWith('..' + sep), 'package resolved outside consumer: ' + path)
}
const session = new Session({ binaryPath: helper, parentPid: process.pid, requestTimeoutMs: 15_000 })
let cell
try {
  const caps = await session.capabilities()
  assert.equal(caps.protocolVersion, 2)
  assert.equal(caps.platform, 'windows')
  assert.ok(caps.observedActions && caps.desktopLease)
  const signal = AbortSignal.timeout(30_000)
  cell = await DesktopCell.start(session, { enableWrites: false }, 'installed-package-probe', signal)
  const { content } = await cell.run('nodeRepl.write((await computer.windows()).length)', signal)
  assert.match(content[0]?.text ?? '', /^\d+$/)
  console.log('PASS: installed runtime enumerated windows:', content[0].text)
  if (!parseArgs({ options: { 'no-overlay': { type: 'boolean' } } }).values['no-overlay']) {
    await checkOverlay(session)
  }
} finally {
  if (cell) await cell.close()
  else await session.dispose()
}

async function checkOverlay(session) {
  const started = await session.startOverlay()
  assert.equal(started.overlay, true)
  assert.ok(Number.isSafeInteger(started.pid) && started.pid > 0)
  assert.equal((await session.stopOverlay()).overlay, false)
  assert.throws(() => process.kill(started.pid, 0), { code: 'ESRCH' })
  console.log('PASS: installed helper started its overlay and reaped the child')
}

process.env.LUNA_HELPER_BIN = join(dirname(helper), 'nonexistent-probe-helper.exe')
assert.equal(findHelperPath(), null)
assert.throws(resolveHelperPath, /Invalid LUNA_HELPER_BIN/)
