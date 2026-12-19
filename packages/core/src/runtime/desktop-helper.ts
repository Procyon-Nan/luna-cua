import { resolveHelperPath } from '../locate.js'
import { Session, type SessionOptions } from '../session.js'

export const acquire = Symbol('acquire')
export const release = Symbol('release')

/** One native process for sequential desktop turns, independent of script heaps. */
export class DesktopHelper {
  private session?: Session
  private idle?: NodeJS.Timeout
  private expired = false
  private closing?: Promise<void>
  private disposed = false

  constructor(private readonly options: Partial<SessionOptions> & { idleTimeoutMs: number }) {}

  get epoch() { return this.session?.alive ? this.session.epoch : null }

  async [acquire](signal: AbortSignal) {
    // A new request may arrive while idle eviction is waiting for the process to exit.
    if (this.closing) await this.closing
    signal.throwIfAborted()
    if (this.disposed) throw new Error('Desktop helper is disposed')
    if (this.session && !this.idle) throw new Error('desktop_busy')
    clearTimeout(this.idle)
    this.idle = undefined
    this.expired = false
    if (this.session?.alive) return { session: this.session, reused: true }
    this.session = undefined
    const session = new Session({
      parentPid: process.pid, ...this.options, binaryPath: this.options.binaryPath ?? resolveHelperPath(),
    })
    session.onError(() => { void session.dispose() })
    session.onState(phase => {
      if (phase === 'expired') this.expired = true
      if (phase === 'interrupted') void session.dispose()
    })
    this.session = session
    return { session, reused: false }
  }

  async [release](discard: boolean) {
    const session = this.session
    if (discard || !session?.alive) return this.shutdown()
    try {
      if ((await session.capabilities()).isolatedTurns !== true) return this.shutdown()
      const result = await session.endTurn()
      // Expiry can arrive while turn.end is in flight.
      if (result.ok !== true || (result.wasActive !== true && !this.expired)) {
        throw new Error('Desktop turn cleanup was not confirmed')
      }
      if (!session.alive) return this.shutdown()
      this.idle = setTimeout(() => { void this.shutdown() }, this.options.idleTimeoutMs).unref()
    } catch (error) {
      await this.shutdown()
      throw error
    }
  }

  private shutdown() {
    clearTimeout(this.idle)
    this.idle = undefined
    if (this.session) {
      this.closing = this.session.dispose().finally(() => { this.closing = undefined })
      this.session = undefined
    }
    return this.closing
  }

  async dispose() {
    this.disposed = true
    await this.shutdown()
  }
}
