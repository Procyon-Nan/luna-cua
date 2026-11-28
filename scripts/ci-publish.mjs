import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { setTimeout } from 'node:timers/promises'

const registry = 'https://registry.npmjs.org'
const [dir, version, tag] = process.argv.slice(2)
assert.ok(dir && version && ['latest', 'next'].includes(tag), 'expected tarball directory, version and tag')

async function integrity(name) {
  const url = registry + '/' + name + '/' + version
  const r = await fetch(url, { headers: { 'cache-control': 'no-cache' }, signal: AbortSignal.timeout(15000) })
  if (r.status === 404) return undefined
  if (!r.ok) throw new Error('Registry returned ' + r.status + ' for ' + url)
  const meta = await r.json()
  assert.equal(meta.name, name)
  assert.equal(meta.version, version)
  assert.ok(meta.dist?.integrity, 'registry omitted integrity for ' + name)
  return meta.dist.integrity
}

for (const part of ['win32-x64', 'core']) {
  const name = '@lunacua/' + part
  const file = resolve(dir, 'lunacua-' + part + '-' + version + '.tgz')
  const expected = 'sha512-' + createHash('sha512').update(readFileSync(file)).digest('base64')
  let actual = await integrity(name)
  if (!actual) {
    execFileSync('npm', ['publish', file, '--access', 'public', '--tag', tag, '--registry', registry], { stdio: 'inherit' })
    // Registry acceptance can precede public visibility by several minutes.
    const deadline = Date.now() + 10 * 60_000
    while (!(actual = await integrity(name)) && Date.now() < deadline) await setTimeout(10_000)
  }
  assert.equal(actual, expected, name + '@' + version + ': registry integrity differs from the tested tarball or version is not visible')
  console.log(name + '@' + version + ' verified')
}
