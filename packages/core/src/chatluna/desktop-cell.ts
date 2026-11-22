import { randomUUID } from 'node:crypto'
import { resolveHelperPath } from '../locate.js'
import { ClickFailure, Session } from '../session.js'
import type { DispatchEvent, Observation } from '../types.js'
import type { DesktopWindow, ViewClick, ViewOptions, WindowView } from '../window.js'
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

function clickTarget(value: unknown): ViewClick {
  const o = record(value)
  if (Object.keys(o).length === 1 && typeof o.element === 'string') return { element: o.element }
  if (Object.keys(o).length === 2 && typeof o.x === 'number' && typeof o.y === 'number') return { x: o.x, y: o.y }
  throw new Error('click expects {element} or {x,y}')
}

export class DesktopCell {
  private readonly windows = new Map<string, DesktopWindow>()
  private readonly views = new Map<string, WindowView>()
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
      if ((await session.capabilities()).desktopLease !== true) throw new Error('computer_run requires a helper with desktopLease support')
      signal.throwIfAborted()
      await session.start(turn)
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

  private updateWindows(current: DesktopWindow[]) {
    const focused = current.find(w => w.focused)?.windowId ?? null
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
      try {
        if (method === 'show') { print(ref); return null }
        if (method === 'windows') {
          const current = await this.session.windows()
          check()
          return this.updateWindows(current)
        }
        if (method === 'click' || method === 'activate') {
          if (!this.writes) throw new Error('desktop writes are disabled')
          if (!this.foreground) throw new Error('foreground changed or unavailable; stop desktop input for this turn')
        }
        if (typeof ref !== 'string') throw new Error('invalid desktop reference')
        if (method === 'activate' || method === 'observe') {
          const w = this.windows.get(ref)
          if (!w) throw new Error('window expired; enumerate again')
          if (method === 'activate') {
            inputInFlight = 'activate'
            await w.activate(this.foreground!)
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
        if (method === 'click') {
          if (this.foreground !== view.observation.window.windowId) throw new Error('activate this window and observe it before clicking')
          const target = clickTarget(arg)
          inputInFlight = 'click'
          const receipt = await view.click(target)
          receipts.push('click: ' + receipt.dispatched)
          return receipt
        }
        throw new Error('unknown desktop method')
      } catch (error) {
        if (error instanceof ClickFailure) receipts.push('click: ' + error.dispatched)
        const data = (error as { data?: { kind?: string } } | null)?.data
        if (data?.kind === 'foreground_changed') {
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
