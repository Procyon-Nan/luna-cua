import { copyFileSync, rmSync } from 'node:fs'

rmSync(new URL('../lib/', import.meta.url), { recursive: true, force: true })
copyFileSync(new URL('../../../LICENSE', import.meta.url), new URL('../LICENSE', import.meta.url))
