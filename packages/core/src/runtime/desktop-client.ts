import { ActionFailure, type Session } from '../session.js'
import type { CursorStyle, DesktopCaptureParams, DesktopReceipt, DesktopScreenshot, MouseButton } from '../types.js'

function args(value: unknown, method: string, allowed: string[]): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value) ||
      Object.keys(value).some(k => !allowed.includes(k))) {
    throw new Error('desktop.' + method + ' accepts ' + allowed.join(', '))
  }
  return value as Record<string, unknown>
}

function pixel({ x, y }: Record<string, unknown>) {
  if (typeof x !== 'number' || typeof y !== 'number') throw new Error('desktop coordinates require numeric x and y')
  return { x, y }
}

function delta(value: unknown): number {
  if (value === undefined) return 0
  if (typeof value !== 'number' || !Number.isInteger(value) || value < -2147483648 || value > 2147483647) throw new Error('wheel delta must be a signed 32-bit integer')
  return value
}

export function observationOptions(value: unknown = {}) {
  const { delay, waitForChange, ...selection } = args(value, 'observe', ['display', 'overview', 'delay', 'waitForChange'])
  const untilChanged = waitForChange !== undefined
  if (untilChanged && delay !== undefined) throw new Error('Choose delay or waitForChange, not both')
  const requested = untilChanged ? waitForChange : delay
  const wait = requested === undefined ? 0 : requested
  if (typeof wait !== 'number' || !Number.isInteger(wait) || wait < 0 || wait > 120_000) {
    throw new Error('Observation wait must be an integer between 0 and 120000 ms')
  }
  return { options: selection as DesktopCaptureParams, wait, untilChanged }
}

export class DesktopClient {
  private dragOwner?: string
  private closed = false
  constructor(private session: Session, private needsScreenshot = false) {}

  private assertOpen() {
    if (this.closed) throw new Error('Windows desktop client is closed')
  }

  get dragging() { return this.dragOwner !== undefined }
  cancelOwnedDrag(id: string) {
    if (this.dragOwner === id) return this.cancelDrag()
  }

  async observe(cursorStyle: CursorStyle, emit: (shot: DesktopScreenshot) => void, options: DesktopCaptureParams) {
    this.assertOpen()
    if (this.needsScreenshot) delete options.waitForChange
    this.needsScreenshot = true
    const shot = await this.session.captureDesktop({ ...options, cursorStyle }).catch(async error => {
      if (error?.code === -32009) await this.cancelDrag(true)
      throw error
    })
    if (shot.dragReleased) this.dragOwner = undefined
    emit(shot)
    this.needsScreenshot = false
    const { width, height, display, displayCount } = shot
    return { width, height, display, displayCount }
  }

  requireScreenshot() {
    this.assertOpen()
    if (this.needsScreenshot) throw new Error('Take a new desktop screenshot before using coordinates')
  }

  async cancelDrag(force = false) {
    if (!force && !this.dragging) return
    this.dragOwner = undefined
    if (!this.session.alive) return
    try { await this.session.desktopCancel() }
    catch (cause) {
      this.closed = true
      await this.session.dispose()
      throw new Error('Desktop drag cleanup failed; the session is closed', { cause })
    }
  }

  async input(method: string, value: unknown, owner?: string) {
    this.assertOpen()
    if (this.needsScreenshot && method !== 'end') throw new Error('Take a new desktop screenshot before sending input')
    if (this.dragging && this.dragOwner !== owner) throw new Error('Finish the active drag before using another input')
    if ((method === 'moveTo' || method === 'end') && this.dragOwner !== owner) throw new Error('The drag is no longer active')
    let request: () => Promise<DesktopReceipt>
    if (method === 'click' || method === 'doubleClick') {
      const double = method === 'doubleClick'
      const o = args(value, method, double ? ['x', 'y', 'button'] : ['x', 'y', 'button', 'clickCount'])
      const { clickCount = double ? 2 : 1, button = 'left' } = o
      if (clickCount !== 1 && clickCount !== 2 && clickCount !== 3) throw new Error('clickCount must be 1, 2 or 3')
      if (typeof button !== 'string' || !['left','right','middle','l','r','m'].includes(button)) throw new Error('invalid button')
      const p = pixel(o)
      request = () => this.session.desktopClick({ ...p, clickCount, button: button as MouseButton })
    } else if (method === 'scroll') {
      const o = args(value, method, ['x', 'y', 'deltaX', 'deltaY'])
      const p = pixel(o), deltaX = delta(o.deltaX), deltaY = delta(o.deltaY)
      request = () => this.session.desktopScroll({ ...p, deltaX, deltaY })
    } else if (method === 'move' || method === 'moveTo' || method === 'start') {
      const p = pixel(args(value, method, ['x','y']))
      if (method === 'start') this.dragOwner = owner
      request = () => method === 'start' ? this.session.desktopMouseDown(p) : this.session.desktopMove(p)
    } else if (method === 'end') {
      request = () => this.session.desktopMouseUp()
    } else if (method === 'press') {
      if (typeof value !== 'string' || !value) throw new Error('press expects a key or chord')
      request = () => this.session.desktopPressKey({ key: value })
    } else if (method === 'type' || method === 'paste') {
      if (typeof value !== 'string') throw new Error(method + ' expects text')
      request = method === 'paste'
        ? () => this.session.desktopPaste({ text: value })
        : () => this.session.desktopTypeText({ text: value })
    } else throw new Error('unsupported desktop input: ' + method)

    try {
      const receipt = await request()
      if (receipt.dispatched !== 'sent') throw new ActionFailure(new Error(method + ': ' + receipt.dispatched), receipt.dispatched === 'not_sent')
      if (method === 'end') this.dragOwner = undefined
    } catch (error) {
      const failure = error instanceof ActionFailure ? error : new ActionFailure(error)
      // The helper can still be executing a timed-out write. Cancellation is
      // ordered after it and releases any synthetic button left down.
      if (failure.dispatched === 'possibly_sent') await this.cancelDrag(true)
      throw failure
    }
  }

  async close() {
    if (this.closed) return
    this.closed = true
    this.dragOwner = undefined
    try { await this.session.desktopClose() }
    catch (error) {
      await this.session.dispose()
      throw error
    }
  }
}
