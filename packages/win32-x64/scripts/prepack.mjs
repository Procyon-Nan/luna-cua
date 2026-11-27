import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { homedir } from 'node:os'
import { fileURLToPath } from 'node:url'

const root = resolve(fileURLToPath(new URL('../../../', import.meta.url)))
const target = 'x86_64-pc-windows-msvc'
const output = join(root, 'target', 'npm')
const cargoHome = resolve(process.env.CARGO_HOME || join(homedir(), '.cargo'))
const flags = process.env.CARGO_ENCODED_RUSTFLAGS?.split('\x1f') ?? (process.env.RUSTFLAGS || '').split(/\s+/)
flags.push(`--remap-path-prefix=${cargoHome}=/cargo`, `--remap-path-prefix=${root}=/luna-cua`)
execFileSync('cargo', ['build', '--locked', '--release', '--target', target,
  '--target-dir', output, '-p', 'lunacua-helper', '-p', 'lunacua-overlay'], {
  cwd: root, stdio: 'inherit', env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.filter(Boolean).join('\x1f') },
})
const pkgDir = fileURLToPath(new URL('../', import.meta.url))
const bin = join(pkgDir, 'bin')
mkdirSync(bin, { recursive: true })
for (const name of ['lunacua-helper.exe', 'lunacua-overlay.exe']) {
  copyFileSync(join(output, target, 'release', name), join(bin, name))
}

copyFileSync(join(root, 'LICENSE'), join(pkgDir, 'LICENSE'))
const notices = join(pkgDir, 'notices')
mkdirSync(notices, { recursive: true })
const { packages } = JSON.parse(execFileSync('cargo', [
  'metadata', '--locked', '--offline', '--format-version', '1', '--filter-platform', target,
], { cwd: root, encoding: 'utf8' }))
const texts = []
for (const pkg of packages.filter(p => p.source)) {
  const names = ['license-mit']
  switch (pkg.license) {
    case '(MIT OR Apache-2.0) AND Unicode-3.0': names.push('license-unicode'); break
    case 'MIT': case 'MIT OR Apache-2.0': case 'Unlicense OR MIT': break
    default: throw new Error('Review license for ' + pkg.name + ': ' + pkg.license)
  }
  const dir = dirname(pkg.manifest_path)
  for (const name of names) {
    const file = readdirSync(dir).find(f => f.toLowerCase() === name)
    if (!file) throw new Error('Missing ' + name + ' for ' + pkg.name)
    texts.push(pkg.name + ' ' + pkg.version + ' — ' + file, readFileSync(join(dir, file), 'utf8').trimEnd(), '')
  }
}
writeFileSync(join(notices, 'cargo.txt'), texts.join('\n'))
const sysroot = execFileSync('rustc', ['--print', 'sysroot'], { cwd: root, encoding: 'utf8' }).trim()
copyFileSync(join(sysroot, 'share/doc/rust/COPYRIGHT-library.html'), join(notices, 'rust-std.html'))
