import type { DesktopCell } from './desktop-cell.js'

interface Turn {
  agent: object
  key: string
  signal: AbortSignal
  stopped?: Error
}

interface Owner {
  turn: Turn
  controller: AbortController
  cell: Promise<DesktopCell>
  tail: Promise<void>
  closing?: Promise<void>
  abort: () => void
}

/** Only the active owner may queue cells. Other turns fail immediately. */
export class DesktopTurns {
  private readonly turns = new WeakMap<object, Turn>()
  private owner?: Owner
  private disposed = false

  constructor(
    private readonly open: (key: string, signal: AbortSignal, onStop: (phase: 'expired' | 'interrupted') => void) => Promise<DesktopCell>,
    private readonly report: (error: unknown) => void,
  ) {}

  begin(agent: object, key: string, signal: AbortSignal): Promise<void> | undefined {
    const previous = this.end(agent) ?? (this.owner?.turn.agent === agent ? this.owner.closing : undefined)
    if (!this.disposed) this.turns.set(agent, { agent, key, signal })
    return previous
  }

  end(agent: object, key?: string): Promise<void> | undefined {
    const turn = this.turns.get(agent)
    if (!turn || (key !== undefined && turn.key !== key)) return
    this.turns.delete(agent)
    if (this.owner?.turn === turn) return this.release(this.owner)
  }

  async run(
    call: { agent?: object; turn?: string; signal: AbortSignal },
    code: string,
  ) {
    const turn = call.agent && this.turns.get(call.agent)
    if (!turn || turn.key !== call.turn || this.disposed) {
      throw new Error('computer_run requires an active ChatLuna agent turn')
    }
    if (turn.stopped) throw turn.stopped
    turn.signal.throwIfAborted()
    call.signal.throwIfAborted()
    const owner = this.owner ?? this.acquire(turn)
    if (owner.turn !== turn || owner.closing) throw new Error('desktop_busy')
    const { controller, cell } = owner
    // Tool and turn can share a signal. Removing this listener must not remove the owner's.
    const cancelCall = () => owner.abort()
    call.signal.addEventListener('abort', cancelCall, { once: true })
    const result = owner.tail.then(async () => {
      const runtime = await cell
      controller.signal.throwIfAborted()
      try {
        const value = await runtime.run(code, controller.signal)
        controller.signal.throwIfAborted()
        return value
      } finally {
        if (runtime.isClosed && !turn.stopped) this.end(turn.agent, turn.key)
      }
    })
    owner.tail = result.then(() => {}, () => {})
    try {
      return await result
    } catch (error) {
      throw turn.stopped ?? error
    } finally {
      call.signal.removeEventListener('abort', cancelCall)
      if (owner.closing) await owner.closing
    }
  }

  dispose(): Promise<void> | undefined {
    this.disposed = true
    if (this.owner) return this.release(this.owner)
  }

  private acquire(turn: Turn): Owner {
    const controller = new AbortController()
    const abort = () => { this.end(turn.agent, turn.key)?.catch(this.report) }
    const cell = this.open(turn.key, controller.signal, phase => {
      if (phase === 'expired') return abort()
      turn.stopped = new Error('Computer Use was stopped by the user with Escape; do not retry in this turn')
      if (this.owner?.turn === turn) this.release(this.owner).catch(this.report)
    })
    const owner: Owner = { turn, controller, cell, tail: Promise.resolve(), abort }
    this.owner = owner
    turn.signal.addEventListener('abort', abort, { once: true })
    // If opening failed, no desktop was acquired; this turn may explicitly try again.
    cell.catch(() => {
      if (!owner.closing) {
        turn.signal.removeEventListener('abort', abort)
        this.owner = undefined
      }
    })
    return owner
  }

  private release(owner: Owner): Promise<void> {
    if (!owner.closing) {
      owner.turn.signal.removeEventListener('abort', owner.abort)
      owner.closing = owner.cell.then(cell => cell.close(), () => {}).finally(() => {
        this.owner = undefined
      })
      owner.controller.abort(new Error('desktop turn ended'))
    }
    return owner.closing
  }
}
