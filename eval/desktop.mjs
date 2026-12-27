import { execFileSync } from 'node:child_process'
import { writeFile } from 'node:fs/promises'
import { createHash } from 'node:crypto'
import { join } from 'node:path'
import { disturb, setup } from './scenarios.mjs'

export const viewport = { width: 960, height: 720 }

export function frameProbe(require) {
  const { jpegjs } = require('playwright-core/lib/utilsBundle')
  const build = execFileSync('cargo', ['build', '--locked', '--example', 'targetprobe', '--message-format=json'], {
    cwd: import.meta.dirname, encoding: 'utf8',
  })
  const exe = build.trim().split('\n').map(line => JSON.parse(line)).find(e => e.executable && e.target.name === 'targetprobe').executable
  return (before, after, ...point) => {
    const input = Buffer.concat([before, after].map(image => jpegjs.decode(image).data))
    const args = [viewport.width, viewport.height, ...point].map(String)
    return JSON.parse(execFileSync(exe, args, { input, encoding: 'utf8' }))
  }
}

function inputState() {
  const el = document.activeElement
  return {
    focus: el.id, value: el.value, selection: [el.selectionStart, el.selectionEnd],
    scroll: scrollY, attempts: window.attempts?.length, modal: document.querySelector('dialog')?.open,
  }
}

function snapshot() {
  const controls = []
  const modal = document.querySelector('dialog[open]')
  for (const el of (modal ?? document).querySelectorAll('button,input,textarea')) {
    const { left, top, right, bottom } = el.getBoundingClientRect()
    if (bottom > 0 && top < innerHeight) controls.push({ id: el.id || el.dataset.window, left, top, right, bottom })
  }
  const visible = []
  if (!modal) document.querySelectorAll('#ledger li').forEach((li, index) => {
    const { top, bottom } = li.getBoundingClientRect()
    if (top >= 0 && bottom <= innerHeight) visible.push(index)
  })
  const ledger = document.querySelector('#ledger')?.getBoundingClientRect()
  const afterAttempt = !!window.attempts?.length && ledger.top >= 0 && ledger.top < innerHeight
  return { controls, visible, afterAttempt, scroll: scrollY }
}

export async function desktop(context, id, dir, trace, compare, targets = true) {
  const pages = {}
  for (const name of id === 'E1' ? ['mail', 'expenses'] : ['expenses']) {
    const page = await context.newPage()
    pages[name] = page
    await page.goto(new URL('../doc/05-operations/fixtures/' + name + '.html', import.meta.url).href)
    await page.evaluate(setup, { id, mail: name === 'mail' })
  }
  const sheet = pages.expenses
  let active = pages.mail ?? sheet
  let baseline, latest, dragPage, changed = false, lost = false
  const capture = () => active.screenshot({ type: 'jpeg', quality: 80 })
  const frames = []
  const seen = new Set()
  const evidence = { visible: 0, afterAttempt: false }

  async function state() {
    const form = await sheet.evaluate(() => ({ records, attempts, shown }))
    const mail = pages.mail && await pages.mail.evaluate(() => ({ draft: draft.value, sends, editedAt }))
    return { ...form, ...mail }
  }

  async function act(kind, args, dispatch) {
    const page = active
    if (latest && latest.page !== page && kind !== 'up' && !dragPage) {
      throw Object.assign(new Error('foreground changed'), {
        data: { kind: 'foreground_changed', dispatched: 'not_sent' },
      })
    }
    const { x, y } = args
    if ('x' in args && !(Number.isInteger(x) && x >= 0 && x < viewport.width &&
        Number.isInteger(y) && y >= 0 && y < viewport.height)) {
      throw Object.assign(new Error('Expected integer coordinates inside the screenshot'), { data: { dispatched: 'not_sent' } })
    }
    if (targets && (kind === 'click' || kind === 'down')) {
      const at = Date.now()
      const changed = compare(latest.data, await capture(), x, y)
      trace.push({ type: 'target', x, y, at, changed, ms: Date.now() - at })
      if (changed) {
        throw Object.assign(new Error('observation is no longer valid: desktop target changed'), {
          data: { kind: 'observation_invalidated', dispatched: 'not_sent' },
        })
      }
    }
    const before = await page.evaluate(inputState)
    const action = { type: 'input', kind, ...args, at: Date.now(), frame: baseline?.index }
    trace.push(action)
    if (kind === 'click') {
      action.from = baseline?.controls.find(r => x >= r.left && y >= r.top && x < r.right && y < r.bottom)?.id
      action.hit = await page.evaluate(([x, y]) => {
        const el = document.elementFromPoint(x, y)
        return el?.id || el?.dataset.window || el?.tagName
      }, [x, y])
    }
    await dispatch(page, action)
    const after = await page.evaluate(inputState)
    action.effect = active !== page || JSON.stringify(before) !== JSON.stringify(after)
    if (id === 'F1' && !lost && after.attempts > before.attempts) {
      lost = true
      action.dispatched = 'possibly_sent'
      throw new Error('Timed out waiting for the input acknowledgement')
    }
    action.dispatched = 'sent'
    return { dispatched: 'sent', route: 'send_input' }
  }

  const session = {
    alive: true,
    onState: () => () => {},
    onDispatch: () => () => {},
    capabilities: async () => ({ desktopLease: true, desktopScreenshotPixels: true, inputInterruption: true }),
    getPolicy: async () => ({ policy: { defaultAppAccess: 'allow' } }),
    async start() {},
    async dispose() { this.alive = false },
    async desktopCancel() {
      if (!dragPage) return
      await dragPage.mouse.move(0, 0)
      await dragPage.mouse.up()
      dragPage = undefined
    },
    async desktopClose() { await this.desktopCancel() },
    async captureDesktop({ waitForChange = 0 } = {}) {
      if (waitForChange && latest) {
        const start = Date.now()
        let changed = false
        while (Date.now() - start < waitForChange && this.alive) {
          changed = compare(latest.data, await capture())
          const remaining = start + waitForChange - Date.now()
          if (changed || remaining <= 0) break
          await new Promise(resolve => setTimeout(resolve, Math.min(250, remaining)))
        }
        trace.push({ type: 'wait', at: start, ms: Date.now() - start, changed })
      }
      const index = frames.length + 1
      const frame = { index, ...await active.evaluate(snapshot) }
      const start = Date.now()
      const data = await capture()
      latest = { page: active, data }
      const file = index + '.jpg'
      trace.push({ type: 'capture', index, file, at: start, ms: Date.now() - start, bytes: data.length,
        hash: createHash('sha256').update(data).digest('hex'),
        page: active === sheet ? 'expenses' : 'mail', visible: frame.visible, scroll: frame.scroll })
      if (dir) await writeFile(join(dir, file), data)
      frames.push(frame)
      return { ...viewport, mediaType: 'image/jpeg', data: data.toString('base64') }
    },
    desktopClick: args => act('click', args, async (page, action) => {
      const { x, y, button, clickCount } = args
      await page.mouse.click(x, y, { button, clickCount })
      if (pages[action.hit] && button === 'left') active = pages[action.hit]
    }),
    desktopPressKey: args => act('press', args, async page => {
      const key = args.key.replace(/^Ctrl\+/i, 'Control+').replace(/\bReturn$/i, 'Enter').replace(/\bEsc$/i, 'Escape')
      if (pages.mail && /^(Alt|Control)\+Tab$/i.test(key)) active = page === sheet ? pages.mail : sheet
      else await page.keyboard.press(key)
    }),
    desktopTypeText: args => act('type', args, page => page.keyboard.insertText(args.text)),
    desktopPaste: args => act('paste', args, page => page.keyboard.insertText(args.text)),
    desktopMove: args => act('move', args, page => page.mouse.move(args.x, args.y)),
    desktopMouseDown: args => act('down', args, async page => {
      await page.mouse.move(args.x, args.y)
      await page.mouse.down()
      dragPage = page
    }),
    desktopMouseUp: () => act('up', {}, async page => {
      await page.mouse.up()
      dragPage = undefined
    }),
    desktopScroll: args => act('scroll', args, async page => {
      await page.mouse.move(args.x, args.y)
      await page.mouse.wheel(args.deltaX, args.deltaY)
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))
    }),
  }

  // Only frames included in a subsequent model request count towards readback.
  async function deliver(indices) {
    for (const index of indices) {
      baseline = frames[index - 1]
      for (const row of baseline.visible) seen.add(row)
      evidence.visible = seen.size
      if (baseline.afterAttempt) evidence.afterAttempt = true
    }
    if (baseline && !changed && (id === 'C1' || id === 'C2')) {
      await sheet.evaluate(disturb, id)
      trace.push({ type: 'disturb', at: Date.now(), id })
      changed = true
    }
  }
  return { session, state, deliver, evidence, pages, frames }
}
