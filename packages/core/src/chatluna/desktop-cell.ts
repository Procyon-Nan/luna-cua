import { randomUUID } from 'node:crypto'
import { resolveHelperPath } from '../locate.js'
import { ActionFailure, Session } from '../session.js'
import type { DesktopIcons, DispatchEvent, Observation, Receipt } from '../types.js'
import type { DesktopWindow, ViewOptions, WindowView } from '../window.js'
import { ComputerKernel } from './kernel.js'

type Block = { type: 'text'; text: string } |
  { type: 'file'; mediaType: string; data: { type: 'data'; data: string } }
type Result = { content: Block[] }
export interface ChatlunaConfig {
  binaryPath?: string
  requestTimeoutMs?: number
  enableWrites?: boolean
}
interface Config extends ChatlunaConfig {
  onDispatch?: (event: DispatchEvent) => void
  onExpired?: () => void
}

// Only metadata crosses into QuickJS. The host returns image bytes directly to ChatLuna.
function describe({ screenshots, ...observation }: Observation) {
  return { ...observation, screenshots: screenshots?.map(({ data, url, ...meta }) => meta) }
}

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('expected an object')
  return value as Record<string, unknown>
}

function options(value: unknown): ViewOptions {
  const o = value == null ? {} : record(value)
  for (const [k, v] of Object.entries(o)) {
    if (k === 'maxWidth') {
      if (typeof v === 'number' && Number.isSafeInteger(v) && v > 0 && v <= 4096) continue
    } else if (['tree', 'screenshot', 'documentText'].includes(k) && typeof v === 'boolean') continue
    throw new Error('invalid observe option: ' + k)
  }
  return o
}

// QuickJS supplies JSON. The bound SDK method validates its argument and classifies preflight errors.
function applyViewAction(view: WindowView, method: string, arg: unknown): Promise<Receipt> {
  switch (method) {
    case 'click': case 'type': case 'press': case 'scroll': case 'drag':
      return Reflect.apply(view[method], view, [arg])
    default: throw new Error('unknown view action')
  }
}

export class DesktopCell {
  private readonly windows = new Map<string, DesktopWindow>()
  private readonly views = new Map<string, WindowView>()
  private icons?: DesktopIcons
  // Set the baseline once; rediscovery after external focus changes cannot authorize taking it back.
  private foreground?: string | null

  private constructor(private session: Session, private kernel: ComputerKernel, private writes: boolean) {}

  static open(config: Config, turn: string, signal: AbortSignal) {
    signal.throwIfAborted()
    return this.start(new Session({ binaryPath: config.binaryPath ?? resolveHelperPath(),
      parentPid: process.pid, requestTimeoutMs: config.requestTimeoutMs }), config, turn, signal)
  }

  static async start(session: Session, config: Config, turn: string, signal: AbortSignal) {
    const cancel = () => { void session.dispose() }
    signal.addEventListener('abort', cancel, { once: true })
    let kernel: ComputerKernel | undefined
    try {
      signal.throwIfAborted()
      if (config.onDispatch) session.onDispatch(config.onDispatch)
      session.onState(phase => { if (phase === 'expired') config.onExpired?.() })
      const caps = await session.capabilities()
      if (!caps.desktopLease || !caps.observedActions) throw new Error('computer_run requires a helper with desktopLease and observedActions support')
      signal.throwIfAborted()
      await session.start(turn)
      // Tool authorization satisfies the default app prompt for this private helper only.
      const { policy } = await session.getPolicy()
      if (policy.defaultAppAccess === 'approve') {
        await session.setPolicy({ ...policy, defaultAppAccess: 'allow' })
      }
      kernel = await ComputerKernel.create(signal)
      signal.throwIfAborted()
      return new DesktopCell(session, kernel, config.enableWrites !== false)
    } catch (error) {
      kernel?.dispose()
      await session.dispose()
      throw error
    } finally {
      signal.removeEventListener('abort', cancel)
    }
  }

  get isClosed() { return this.kernel.isClosed || !this.session.alive }

  private foregroundForInput() {
    if (!this.writes) throw new Error('desktop writes are disabled')
    if (!this.foreground) throw new Error('foreground changed, unavailable, or input stopped; this turn can only read back')
    return this.foreground
  }

  private updateWindows({ windows: current, foregroundId: focused }: Awaited<ReturnType<Session['windowSnapshot']>>) {
    if (this.foreground === undefined) this.foreground = focused
    else if (this.foreground !== focused) this.foreground = null

    const refs = new Map([...this.windows].map(([ref, w]) => [w.windowId, ref]))
    const ids = new Set(current.map(w => w.windowId))
    for (const [ref, view] of this.views) if (!ids.has(view.observation.window.windowId)) this.views.delete(ref)
    this.windows.clear()
    return current.map(w => {
      const ref = refs.get(w.windowId) ?? randomUUID()
      this.windows.set(ref, w)
      const { observe, activate, ...summary } = w
      return { ...summary, ref }
    })
  }

  private afterClick(receipt: Receipt) {
    if (receipt.dispatched === 'possibly_sent' || receipt.foregroundChanged) this.foreground = null
    else if (receipt.dispatched === 'sent' && receipt.handoffWindowId) this.foreground = receipt.handoffWindowId
  }

  async run(code: string, signal: AbortSignal): Promise<Result> {
    const content: Block[] = []
    const receipts: string[] = []
    let textLeft = 32_768, imageLeft = 8 * 1024 * 1024, filesLeft = 4
    let inputInFlight: string | undefined
    const check = () => {
      signal.throwIfAborted()
      if (this.isClosed) throw new Error('desktop cell is closed')
    }
    const print = (value: unknown) => {
      if (textLeft <= 0) throw new Error('cell text limit reached')
      const text = typeof value === 'string' ? value : JSON.stringify(value) ?? 'undefined'
      const part = text.slice(0, textLeft)
      textLeft -= Math.max(1, part.length)
      content.push({ type: 'text', text: part + (part.length < text.length ? '\n[truncated]' : '') })
    }
    const invoke = async (method: string, [ref, arg]: unknown[]) => {
      check()
      const keyboard = method === 'type' || method === 'press'
      try {
        if (method === 'show') { print(ref); return null }
        if (method === 'windows') {
          const current = await this.session.windowSnapshot()
          check()
          return this.updateWindows(current)
        }
        if (method === 'desktop' || method === 'showDesktop') {
          if (!(await this.session.capabilities()).desktopIcons) throw new Error('this helper lacks desktop icon support')
          if (this.foreground === undefined) this.updateWindows(await this.session.windowSnapshot())
          if (method === 'showDesktop') {
            const expected = this.foregroundForInput()
            this.icons = undefined
            inputInFlight = method
            this.foreground = (await this.session.showDesktop(expected)).surfaceId
            receipts.push('desktop shown')
            return null
          }
          const snapshot = await this.session.desktopIcons()
          check()
          this.icons = snapshot
          return { ref: snapshot.observationId, icons: snapshot.icons }
        }
        if (typeof ref !== 'string') throw new Error('invalid desktop reference')
        if (method === 'openIcon') {
          const snap = this.icons
          if (snap?.observationId !== ref) throw new Error('desktop observation expired')
          if (this.foregroundForInput() !== snap.surfaceId) throw new Error('show the desktop and observe its icons before opening one')
          if (typeof arg !== 'string' || !snap.icons.some(icon => icon.id === arg)) throw new Error('select an icon from this observation')
          this.icons = undefined
          inputInFlight = method
          const receipt = await this.session.openDesktopIcon(snap.observationId, arg)
          this.afterClick(receipt)
          receipts.push('desktop double-click: ' + describeReceipt(receipt))
          return receipt
        }
        if (method === 'activate' || method === 'observe') {
          const w = this.windows.get(ref)
          if (!w) throw new Error('window expired; enumerate again')
          if (method === 'activate') {
            const expected = this.foregroundForInput()
            if (w.windowId === expected) {
              // An old focused flag cannot authorize taking focus back from another window.
              this.updateWindows(await this.session.windowSnapshot())
              this.foregroundForInput()
              receipts.push('already foreground: ' + w.windowId)
              return null
            }
            this.icons = undefined
            inputInFlight = 'activate'
            await w.activate(expected)
            this.foreground = w.windowId
            receipts.push('activated: ' + w.windowId)
            return null
          }
          const view = await w.observe(options(arg))
          check()
          for (const [id, old] of this.views) if (old.observation.window.windowId === w.windowId) this.views.delete(id)
          if (this.views.size >= 4) this.views.delete(this.views.keys().next().value!)
          const viewRef = randomUUID()
          this.views.set(viewRef, view)
          return { ...describe(view.observation), ref: viewRef }
        }
        const view = this.views.get(ref)
        if (!view) throw new Error('view expired; observe the window again')
        if (method === 'showView') {
          const { screenshots = [] } = view.observation
          const size = screenshots.reduce((n, s) => n + Buffer.byteLength(s.data, 'base64'), 0)
          if (screenshots.length > filesLeft || size > imageLeft) throw new Error('cell image limit reached; request a smaller screenshot')
          // The model reads IDs from the formatted tree; keep image geometry ahead of long text.
          const { screenshots: images, elements, tree, documentText, ...meta } = describe(view.observation)
          print({ ...meta, screenshots: images, tree, documentText })
          imageLeft -= size
          filesLeft -= screenshots.length
          for (const shot of screenshots) content.push({ type: 'file', mediaType: shot.mediaType, data: { type: 'data', data: shot.data } })
          return null
        }
        if (this.foregroundForInput() !== view.observation.window.windowId) throw new Error('activate this window and observe it before input')
        inputInFlight = method
        const receipt = await applyViewAction(view, method, arg)
        if (method === 'click') this.afterClick(receipt)
        else if (receipt.foregroundChanged || (keyboard && receipt.dispatched === 'possibly_sent')) this.foreground = null
        receipts.push(method + ': ' + describeReceipt(receipt))
        return receipt
      } catch (error) {
        if (error instanceof ActionFailure) receipts.push(method + ': ' + error.dispatched)
        const data = (error as { data?: { kind?: string } } | null)?.data
        if (data?.kind === 'foreground_changed' || data?.kind === 'keyboard_focus_changed' ||
            ((keyboard || method === 'click' || method === 'openIcon' || method === 'showDesktop') &&
              error instanceof ActionFailure && error.dispatched === 'possibly_sent')) {
          if (method === 'observe' && this.windows.get(ref as string)?.windowId !== this.foreground) {
            throw new Error('cannot capture a background window; request its tree or activate it first', { cause: error })
          }
          this.foreground = null
        }
        throw error
      } finally { inputInFlight = undefined }
    }
    try {
      await this.kernel.run(code, invoke, signal)
    } catch (error) {
      // Preserve completed dispatch evidence even when a later line of JS fails.
      if (inputInFlight) receipts.push(inputInFlight + ': possibly_sent; observe before further input')
      if (!receipts.length) throw error
      throw new Error(String(error) + '\n' + receipts.join('\n'), { cause: error })
    }
    if (receipts.length) content.push({ type: 'text', text: receipts.join('\n') })
    if (!content.length) content.push({ type: 'text', text: 'Cell completed.' })
    return { content }
  }

  close(): Promise<void> {
    this.kernel.dispose()
    this.windows.clear()
    this.views.clear()
    return this.session.dispose()
  }
}

function describeReceipt(receipt: Receipt) {
  const window = receipt.handoffWindowId ? '; verified foreground: ' + receipt.handoffWindowId
    : receipt.availableWindowId ? '; verified background candidate: ' + receipt.availableWindowId : ''
  return receipt.dispatched + window + (receipt.warning ? '; ' + receipt.warning : '')
}
