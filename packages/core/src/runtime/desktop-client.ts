import { randomUUID } from 'node:crypto'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { ActionFailure, type Session } from '../session.js'
import type { CursorStyle, DesktopReceipt, MouseButton } from '../types.js'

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

export class DesktopClient {
  private needsScreenshot = false
  private directory?: string
  private dragOwner?: string
  private closed = false
  constructor(private session: Session) {}

  private assertOpen() {
    if (this.closed) throw new Error('Windows desktop client is closed')
  }

  get dragging() { return this.dragOwner !== undefined }
  cancelOwnedDrag(id: string) {
    if (this.dragOwner === id) return this.cancelDrag()
  }

  async screenshot(cursorStyle: CursorStyle, check: () => void) {
    this.assertOpen()
    this.needsScreenshot = true
    const shot = await this.session.captureDesktop({ cursorStyle }).catch(async error => {
      if (error?.code === -32009 && this.session.alive) await this.cancelDrag(true)
      throw error
    })
    check()
    this.assertOpen()
    if (shot.bytes > 8 * 1024 * 1024) throw new Error('desktop screenshot exceeds 8 MiB')
    this.directory ??= mkdtempSync(join(tmpdir(), 'lunacua-desktop-'))
    const filepath = join(this.directory, randomUUID() + '.jpg')
    writeFileSync(filepath, Buffer.from(shot.data, 'base64'), { mode: 0o600 })
    this.needsScreenshot = false
    return [{ filepath, data_url: shot.url ?? 'data:image/jpeg;base64,' + shot.data, width: shot.width, height: shot.height }]
  }

  async cancelDrag(force = false) {
    if (!force && !this.dragging) return
    this.dragOwner = undefined
    try { await this.session.desktopCancel() }
    catch (cause) {
      try { await this.session.dispose() }
      finally { this.dispose() }
      throw new Error('Desktop drag cleanup failed; the session is closed', { cause })
    }
  }

  async input(method: string, value: unknown, owner?: string) {
    this.assertOpen()
    if (this.needsScreenshot && method !== 'end') throw new Error('Take a new desktop screenshot before sending input')
    if (this.dragging && this.dragOwner !== owner) throw new Error('Finish the active drag before using another input')
    if ((method === 'move_to' || method === 'end') && this.dragOwner !== owner) throw new Error('The drag is no longer active')
    let request: () => Promise<DesktopReceipt>
    if (method === 'click') {
      const o = args(value, method, ['x', 'y', 'click_count', 'mouse_button'])
      const { click_count = 1, mouse_button = 'left' } = o
      if (click_count !== 1 && click_count !== 2 && click_count !== 3) throw new Error('click_count must be 1, 2 or 3')
      if (typeof mouse_button !== 'string' || !['left','right','middle','l','r','m'].includes(mouse_button)) throw new Error('invalid mouse_button')
      const p = pixel(o)
      request = () => this.session.desktopClick({ ...p, clickCount: click_count, button: mouse_button as MouseButton })
    } else if (method === 'scroll') {
      const o = args(value, method, ['x','y','delta_x','delta_y'])
      const p = pixel(o), deltaX = delta(o.delta_x), deltaY = delta(o.delta_y)
      request = () => this.session.desktopScroll({ ...p, deltaX, deltaY })
    } else if (method === 'move' || method === 'move_to' || method === 'start') {
      const p = pixel(args(value, method, ['x','y']))
      if (method === 'start') this.dragOwner = owner
      request = () => method === 'start' ? this.session.desktopMouseDown(p) : this.session.desktopMove(p)
    } else if (method === 'end') {
      request = () => this.session.desktopMouseUp()
    } else if (method === 'press_key') {
      const { key } = args(value, method, ['key'])
      if (typeof key !== 'string' || !key) throw new Error('press_key expects a key or chord')
      request = () => this.session.desktopPressKey({ key })
    } else if (method === 'type_text' || method === 'paste') {
      const { text } = args(value, method, ['text'])
      if (typeof text !== 'string') throw new Error(method + ' expects text')
      request = () => method === 'paste' ? this.session.desktopPaste({ text }) : this.session.desktopTypeText({ text })
    } else throw new Error('unsupported desktop input: ' + method)

    try {
      const receipt = await request()
      if (receipt.dispatched !== 'sent') throw new ActionFailure(new Error(method + ': ' + receipt.dispatched), receipt.dispatched === 'not_sent')
      if (method === 'end') this.dragOwner = undefined
    } catch (error) {
      const failure = error instanceof ActionFailure ? error : new ActionFailure(error)
      // The helper can still be executing a timed-out write. Cancellation is
      // ordered after it and releases any synthetic button left down.
      if (failure.dispatched === 'possibly_sent' && this.session.alive) await this.cancelDrag(true)
      throw failure
    }
  }

  async close() {
    if (this.closed) return
    try { await this.session.desktopClose() }
    catch (error) {
      await this.session.dispose()
      throw error
    } finally { this.dispose() }
  }

  dispose() {
    this.closed = true
    this.dragOwner = undefined
    if (this.directory) { rmSync(this.directory, { recursive: true, force: true }); this.directory = undefined }
  }
}
