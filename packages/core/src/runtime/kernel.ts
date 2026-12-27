import { once } from 'node:events'
import { Worker } from 'node:worker_threads'

export type ComputerMode = 'window' | 'desktop'

type Invoke = (method: string, args: unknown[]) => Promise<unknown>
type Active = { invoke: Invoke; finish: (error?: Error) => void; allowWait: (ms: number) => void }

// Only the running cell can reach the host through its invoke callback.
export class ComputerKernel {
  private active?: Active
  private closed = false
  private readonly flag = new Int32Array(new SharedArrayBuffer(4))
  private readonly worker: Worker

  private constructor(mode: ComputerMode) {
    this.worker = new Worker(new URL('./kernel-worker.js', import.meta.url), {
      workerData: { flag: this.flag, mode },
      execArgv: [],
      resourceLimits: { maxOldGenerationSizeMb: 64 },
    })
    this.worker.on('error', error => this.close(error))
    this.worker.on('exit', () => this.close(new Error('Computer kernel stopped')))
  }

  get isClosed(): boolean {
    return this.closed
  }

  get isRunning(): boolean { return !!this.active }

  allowWait(ms: number) { this.active?.allowWait(ms) }

  endTurn() {
    if (this.active) this.dispose()
    if (this.closed) return
    // Invalidate guest handles before the next script in this worker's FIFO.
    this.worker.postMessage(null)
    this.worker.unref()
  }

  static async create(signal?: AbortSignal, mode: ComputerMode = 'window'): Promise<ComputerKernel> {
    signal?.throwIfAborted()
    const kernel = new ComputerKernel(mode)
    try {
      const timeout = AbortSignal.timeout(10_000)
      await once(kernel.worker, 'message', { signal: signal ? AbortSignal.any([signal, timeout]) : timeout })
      kernel.worker.on('message', msg => {
        const cell = kernel.active
        if (!cell) return
        if (msg.type === 'call') {
          void kernel.reply(cell, msg.method, msg.ref, msg.json)
        } else if (msg.type === 'end') {
          const error = msg.error && Object.assign(new Error(msg.error.message), msg.error)
          if (msg.fatal) kernel.close(error)
          else cell.finish(error)
        }
      })
      return kernel
    } catch (error) {
      kernel.dispose()
      throw error
    }
  }

  /** Cells share a QuickJS global scope and support top-level await. */
  async run(code: string, invoke: Invoke, signal: AbortSignal): Promise<void> {
    signal.throwIfAborted()
    if (this.closed) throw new Error('Computer kernel is closed')
    if (this.active) throw new Error('Computer kernel is busy')
    if (Buffer.byteLength(code) > 64 * 1024) throw new Error('Code exceeds 64 KiB')
    return new Promise<void>((resolve, reject) => {
      const abort = () => this.close(new Error('Computer cell aborted', { cause: signal.reason }))
      const timeout = () => this.close(new Error('Computer cell timed out'))
      const started = performance.now()
      let timer = setTimeout(timeout, 30_000)
      let allowance = 0
      signal.addEventListener('abort', abort, { once: true })
      this.active = {
        invoke,
        allowWait(ms) {
          // Bound the whole script even when it requests observations in a loop.
          if (allowance === 120_000) return
          allowance = Math.min(120_000, allowance + ms)
          clearTimeout(timer)
          timer = setTimeout(timeout, Math.max(0, started + 30_000 + allowance - performance.now()))
        },
        finish: error => {
          clearTimeout(timer)
          signal.removeEventListener('abort', abort)
          this.active = undefined
          if (error) reject(error)
          else resolve()
        },
      }
      this.worker.ref()
      this.worker.postMessage(code)
    })
  }

  private async reply(cell: Active, method: string, ref: string | null, json: string) {
    let reply: string
    try {
      const args: unknown[] = JSON.parse(json)
      if (!Array.isArray(args)) throw new Error('Invalid host call arguments')
      if (ref !== null) args.unshift(ref)
      const result = await cell.invoke(method, args)
      reply = JSON.stringify({ ok: true, result })
      if (Buffer.byteLength(reply) > 1024 * 1024) throw new Error('Host response exceeds the size limit')
    } catch (cause) {
      const error = cause as { message?: string; code?: number | string; dispatched?: string } | null
      reply = JSON.stringify({ ok: false, message: String(error?.message ?? cause).slice(0, 8192),
        code: error?.code, dispatched: error?.dispatched })
    }
    if (this.active !== cell) return
    this.worker.postMessage(reply)
    Atomics.store(this.flag, 0, 1)
    Atomics.notify(this.flag, 0)
  }

  private close(error: Error) {
    if (this.closed) return
    this.closed = true
    this.active?.finish(error)
    void this.worker.terminate()
  }

  dispose(): void {
    this.close(new Error('Computer kernel is closed'))
  }
}
