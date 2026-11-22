/**
 * 定位 helper 可执行文件。
 *
 * 查找顺序：
 * 1. `LUNA_HELPER_BIN` 环境变量（测试与调试）
 * 2. 包内 `bin/` 目录（发布时随包分发）
 * 3. 仓库内的 `target/{release,debug}`（开发时）
 *
 * 找不到就抛错而不是回退到「跳过功能」：computer use 是显式启用的能力，
 * 静默降级会让模型收到一堆看不懂的失败。
 */

import { existsSync, statSync } from 'node:fs'
import { dirname, join, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

const BINARY_NAME = process.platform === 'win32' ? 'lunacua-helper.exe' : 'lunacua-helper'

/** 包根目录。`src/`（源码）与 `lib/`（构建产物）都在包根下一层。 */
function packageRoot(): string {
  const here = dirname(fileURLToPath(import.meta.url))
  const parent = resolve(here, '..')
  // 构建产物在 `lib/` 下多一层：`lib/` 与 `lib/chatluna/` 都向上找到包根。
  return parent.endsWith(`${sep}lib`) ? resolve(parent, '..') : parent
}

/** 返回第一个存在的候选路径。 */
export function findHelperPath(): string | null {
  const candidates: string[] = []

  const configured = process.env.LUNA_HELPER_BIN
  if (configured) candidates.push(configured)

  const root = packageRoot()
  candidates.push(
    join(root, 'bin', BINARY_NAME),
    join(root, '..', '..', 'target', 'release', BINARY_NAME),
    join(root, '..', '..', 'target', 'debug', BINARY_NAME),
  )

  for (const candidate of candidates) {
    try {
      if (existsSync(candidate) && statSync(candidate).isFile()) return candidate
    } catch {
      // 权限不足等情况下继续找下一个候选。
    }
  }
  return null
}

/**
 * 解析 helper 路径。找不到时抛错并列出尝试过的位置，
 * 便于用户自己判断是没构建还是路径配错。
 */
export function resolveHelperPath(): string {
  const found = findHelperPath()
  if (found) return found
  const root = packageRoot()
  throw new Error(
    `lunacua-helper binary not found. Set LUNA_HELPER_BIN, or build it with ` +
      `"cargo build --release" (checked: ${join(root, 'bin', BINARY_NAME)}, ` +
      `${join(root, '..', '..', 'target', 'release', BINARY_NAME)})`,
  )
}