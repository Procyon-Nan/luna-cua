import { statSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join, resolve } from 'node:path'

const require = createRequire(import.meta.url)
const platform = process.platform + '-' + process.arch
const nativePackage = platform === 'win32-x64' ? '@lunacua/win32-x64' : undefined
const isFile = (path: string) => statSync(path, { throwIfNoEntry: false })?.isFile() === true

/** An explicit development path is authoritative. Otherwise use only the installed platform package. */
export function findHelperPath(): string | null {
  const configured = process.env.LUNA_HELPER_BIN
  if (configured) return isFile(configured) ? resolve(configured) : null
  if (!nativePackage) return null
  let helper: string
  try {
    helper = require.resolve(nativePackage + '/helper')
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'MODULE_NOT_FOUND') return null
    throw error
  }
  return isFile(join(dirname(helper), 'lunacua-overlay.exe')) ? helper : null
}

export function resolveHelperPath(): string {
  const helper = findHelperPath()
  if (helper) return helper
  if (process.env.LUNA_HELPER_BIN) throw new Error('Invalid LUNA_HELPER_BIN: ' + process.env.LUNA_HELPER_BIN)
  if (!nativePackage) throw new Error('No packaged luna-cua backend for ' + platform)
  throw new Error('Missing helper or overlay from ' + nativePackage + '; install @lunacua/core with optional dependencies enabled')
}
