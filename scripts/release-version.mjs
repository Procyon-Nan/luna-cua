import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { appendFileSync, readFileSync, writeFileSync } from 'node:fs'
import semver from 'semver'

const core = 'packages/core/package.json'
const platform = 'packages/win32-x64/package.json'
const json = path => JSON.parse(readFileSync(path, 'utf8'))
const version = json(core).version
const cargo = readFileSync('Cargo.toml', 'utf8')
const field = /(\[workspace\.package\]\s+version\s*=\s*")([^"]+)(")/
assert.equal(json(platform).version, version, 'platform version differs from core')
assert.equal(json(core).optionalDependencies['@lunacua/win32-x64'], version, 'platform dependency must be exact')
assert.equal(json('package.json').version, version, 'workspace version differs from core')
assert.equal(cargo.match(field)?.[2], version, 'Cargo workspace version differs from core')

function checkIncrease(next, previous) {
  assert.ok(semver.valid(next) === next && semver.gt(next, previous), 'expected a higher SemVer version than ' + previous)
}

const [command, arg] = process.argv.slice(2)
if (command === 'bump') {
  checkIncrease(arg, version)
  for (const path of ['package.json', core, platform]) {
    const pkg = json(path)
    pkg.version = arg
    if (path === core) pkg.optionalDependencies['@lunacua/win32-x64'] = arg
    writeFileSync(path, JSON.stringify(pkg, null, 2) + '\n')
  }
  writeFileSync('Cargo.toml', cargo.replace(field, (_, prefix, old, suffix) => prefix + arg + suffix))
  execFileSync(process.execPath, [process.env.npm_execpath, 'install', '--package-lock-only', '--ignore-scripts', '--no-audit', '--no-fund'], { stdio: 'inherit' })
  execFileSync('cargo', ['update', '--workspace'], { stdio: 'inherit' })
  console.log(version + ' → ' + arg + '; update CHANGELOG.md before committing.')
} else if (command === 'detect') {
  const previous = /^0{40}$/.test(arg) ? version :
    JSON.parse(execFileSync('git', ['show', arg + ':' + core], { encoding: 'utf8' })).version
  if (previous !== version) checkIncrease(version, previous)
  const tag = semver.prerelease(version) ? 'next' : 'latest'
  const output = 'release=' + (previous !== version) + '\nversion=' + version + '\ntag=' + tag + '\n'
  process.stdout.write(output)
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, output)
} else {
  throw new Error('Expected bump <version> or detect <before-sha>')
}
