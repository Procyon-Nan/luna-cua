import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const target = 'x86_64-pc-windows-msvc'
const output = join(root, 'target', 'npm')
execFileSync('cargo', ['build', '--locked', '--release', '--target', target,
  '--target-dir', output, '-p', 'lunacua-helper', '-p', 'lunacua-overlay'], { cwd: root, stdio: 'inherit' })
const bin = fileURLToPath(new URL('../bin/', import.meta.url))
mkdirSync(bin, { recursive: true })
for (const name of ['lunacua-helper.exe', 'lunacua-overlay.exe']) {
  copyFileSync(join(output, target, 'release', name), join(bin, name))
}
