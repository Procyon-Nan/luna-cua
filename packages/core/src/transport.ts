/**
 * helper 的传输层：u32 LE 长度前缀 + JSON。
 *
 * 设计约束（见 `doc/03-protocol/lunacua-protocol.md`）：
 * - 前缀是 payload 的 UTF-8 字节数，不含自身 4 字节
 * - 一帧一条 JSON，无跨帧状态
 * - 半帧留在缓冲等更多数据
 *
 * 媒体字段由 Session 根据方法的返回类型补全。
 */

import type { ChildProcess } from 'node:child_process'
import { spawn } from 'node:child_process'
import { EventEmitter } from 'node:events'

/** 单个出站请求的最大字节数。 */
const MAX_WRITE_FRAME = 8 * 1024 * 1024
/** 入站帧包含截图和音频，允许比请求更大的载荷。 */
const MAX_READ_FRAME = 64 * 1024 * 1024

export interface TransportOptions {
  /** helper 可执行文件路径。 */
  binaryPath: string
  /** 父进程监视目标。helper 在这个进程消失时退出。 */
  parentPid?: number
  /** 额外参数。 */
  args?: string[]
  /** 环境变量。 */
  env?: Record<string, string>
  /** 单个请求的默认超时。0 表示不超时。 */
  requestTimeoutMs?: number
}

export interface RpcError extends Error {
  code: number
  data?: unknown
}

/** 帧在调用 stdin.write 之前即被拒绝；helper 不会收到这条请求。 */
export class RequestNotWritten extends Error {}

interface PendingRequest {
  resolve: (value: unknown) => void
  reject: (error: Error) => void
  timer?: NodeJS.Timeout
}

/**
 * stdio 上的 JSON-RPC 客户端。
 *
 * 事件分两类：
 * - `response`：带 id 的响应，按 id 匹配到 pending 请求
 * - `event`：通知（`event.dispatch` / `event.state`），
 *   通过 EventEmitter 抛给上层
 */
export class Transport extends EventEmitter {
  private readonly child: ChildProcess
  private readonly exited: Promise<void>
  private readonly header = Buffer.alloc(4)
  private incoming = this.header
  private filled = 0
  private nextId = 1
  private readonly pending = new Map<number, PendingRequest>()
  private interrupted = false
  private closed = false
  private readonly requestTimeoutMs?: number
  private stderrTail = ''

  constructor(options: TransportOptions) {
    super()
    this.requestTimeoutMs = options.requestTimeoutMs

    const args = [...(options.args ?? [])]
    if (options.parentPid !== undefined) {
      args.push('--parent-pid', String(options.parentPid))
    }

    this.child = spawn(options.binaryPath, args, {
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
      env: { ...process.env, ...options.env },
    })

    this.child.stdout?.on('data', (chunk: Buffer) => this.onData(chunk))
    this.child.stdin?.on('error', (error: Error) => this.fail(error))
    this.child.stderr?.on('data', (chunk: Buffer) => {
      this.stderrTail = (this.stderrTail + chunk.toString('utf8')).slice(-4096)
      this.emit('stderr', chunk.toString('utf8'))
    })
    this.child.on('error', (error) => this.shutdown(error))
    // close 在 stdout 排空后触发，最后一条已经到达的回执仍能正常结算。
    this.exited = new Promise(resolve => this.child.once('close', resolve))
    this.child.once('close', (code, signal) => {
      const detail = this.stderrTail.trim()
      // 退出码 130 表示 helper 被中断。
      // 退出码 0 表示正常关闭（shutdown 或 stdin EOF）。
      const error =
        code === 130
          ? new Error('luna-cua helper was interrupted')
          : code === 0
            ? new Error('luna-cua helper exited normally')
            : new Error(
                `luna-cua helper exited (code=${code}, signal=${signal})` +
                  (detail ? `: ${detail}` : ''),
              )
      this.shutdown(error, code === 0)
      // Physical Escape exits directly after releasing input, even if stdout is blocked.
      if (code === 130 && !this.interrupted) this.emit('event.state', { phase: 'interrupted' })
    })
  }

  get pid(): number | undefined {
    return this.child.pid
  }

  get lastStderr(): string {
    return this.stderrTail
  }

  /** 当前是否可用。 */
  get alive(): boolean {
    return !this.closed
  }

  /** 发一个请求并等待响应。 */
  request<T = unknown>(method: string, params: unknown = {}, timeoutMs?: number): Promise<T> {
    const stdin = this.child.stdin
    if (this.closed || !stdin?.writable) {
      return Promise.reject(new RequestNotWritten('luna-cua helper connection is closed'))
    }
    const id = this.nextId++
    let payload: Buffer
    try {
      payload = Buffer.from(JSON.stringify({ jsonrpc: '2.0', id, method, params }), 'utf8')
    } catch (cause) {
      return Promise.reject(new RequestNotWritten('could not encode request as JSON', { cause }))
    }
    if (payload.length > MAX_WRITE_FRAME) {
      return Promise.reject(
        new RequestNotWritten(
          `request frame is ${payload.length} bytes, over the ${MAX_WRITE_FRAME} limit`,
        ),
      )
    }

    return new Promise<T>((resolve, reject) => {
      const entry: PendingRequest = { resolve: resolve as (v: unknown) => void, reject }
      let effective = timeoutMs ?? this.requestTimeoutMs ?? (
        ['capture_desktop', 'desktop_type_text', 'desktop_paste', 'launch_app'].includes(method) ? 15_000 :
        method.startsWith('desktop_') ? 10_000 : 60_000
      )
      if (effective > 0) {
        if (method === 'capture_desktop') {
          const wait = (params as { waitForChange?: number } | null)?.waitForChange
          if (typeof wait === 'number' && wait > 0 && wait <= 120_000) effective += wait
        }
        entry.timer = setTimeout(() => {
          // 超时只结束本地等待；调用方须读回界面状态后再决定是否重试。
          this.pending.delete(id)
          const error = new Error(
            `luna-cua request ${method} timed out after ${effective} ms; ` +
              'the action may have been dispatched, observe before retrying',
          ) as RpcError
          error.code = -32009
          reject(error)
          this.emit('protocolError', error)
        }, effective)
      }
      this.pending.set(id, entry)

      const header = Buffer.alloc(4)
      header.writeUInt32LE(payload.length, 0)
      const onWrite = (error?: Error | null) => {
        if (error) {
          this.pending.delete(id)
          clearTimeout(entry.timer)
          reject(error)
          this.emit('protocolError', error)
        }
      }
      try {
        stdin.write(Buffer.concat([header, payload]), onWrite)
      } catch (error) {
        onWrite(error instanceof Error ? error : new Error(String(error)))
      }
    })
  }

  /** 发一个通知（无响应）。 */
  notify(method: string, params: unknown = {}): void {
    if (this.closed) return
    const payload = Buffer.from(
      JSON.stringify({ jsonrpc: '2.0', method, params }),
      'utf8',
    )
    const header = Buffer.alloc(4)
    header.writeUInt32LE(payload.length, 0)
    this.child.stdin?.write(Buffer.concat([header, payload]))
  }

  /** 关闭连接并等待进程退出。 */
  async dispose(): Promise<void> {
    if (this.closed) return this.exited
    try {
      await this.request('shutdown', {}, 5_000)
    } catch {
      // shutdown 请求失败时仍关闭输入流。
    }
    this.child.stdin?.end()
    const timer = setTimeout(() => this.child.kill(), 3_000)
    try {
      await this.exited
    } finally {
      clearTimeout(timer)
    }
  }

  private onData(chunk: Buffer): void {
    let offset = 0
    while (!this.closed && offset < chunk.length) {
      const target = this.incoming
      const count = chunk.copy(target, this.filled, offset)
      this.filled += count
      offset += count
      if (this.filled < target.length) return
      this.filled = 0

      if (target === this.header) {
        const length = target.readUInt32LE()
        if (!length || length > MAX_READ_FRAME) {
          this.fail(new Error('invalid helper frame length: ' + length))
          return
        }
        this.incoming = Buffer.allocUnsafe(length)
      } else {
        this.incoming = this.header
        this.onFrame(target)
      }
    }
  }

  private onFrame(payload: Buffer): void {
    let message: Record<string, unknown>
    try {
      message = JSON.parse(payload.toString('utf8')) as Record<string, unknown>
      if (!message || typeof message !== 'object' || Array.isArray(message)) {
        throw new Error('expected a JSON-RPC object')
      }
    } catch (error) {
      this.fail(new Error(`invalid helper frame: ${String(error)}`))
      return
    }

    const id = message.id
    const error = message.error as { code?: number; message?: string; data?: unknown } | undefined
    if (id === null && error) {
      this.fail(new Error(error.message ?? 'helper failed before responding to a request'))
      return
    }
    if (typeof id === 'number') {
      const entry = this.pending.get(id)
      if (!entry) {
        this.emit('protocolError', new Error(`response for unknown request id ${id}`))
        return
      }
      if (!error && !('result' in message)) {
        this.fail(new Error('helper response missing result'))
        return
      }
      this.pending.delete(id)
      clearTimeout(entry.timer)

      if (error) {
        const rpcError = new Error(error.message ?? 'helper returned an error') as RpcError
        rpcError.code = error.code ?? -32603
        rpcError.data = error.data
        entry.reject(rpcError)
        if ((error.data as { kind?: string } | undefined)?.kind === 'timeout') this.emit('protocolError', rpcError)
        return
      }
      entry.resolve(message.result)
      return
    }

    const method = message.method
    if (typeof method === 'string') {
      if (method === 'event.state' && (message.params as { phase?: string })?.phase === 'interrupted') this.interrupted = true
      this.emit('event', { method, params: message.params })
      this.emit(method, message.params)
    } else {
      this.fail(new Error('invalid helper message'))
    }
  }

  private fail(error: Error): void {
    this.child.kill()
    this.shutdown(error)
  }

  private shutdown(error: Error, normal = false): void {
    if (this.closed) return
    this.closed = true
    this.incoming = this.header
    for (const [id, entry] of this.pending) {
      clearTimeout(entry.timer)
      entry.reject(error)
      this.pending.delete(id)
    }
    this.emit('closed', error, normal)
  }
}
