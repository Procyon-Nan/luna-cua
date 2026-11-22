import { RequestNotWritten, type RpcError } from './transport.js'

/** 点击没有返回有效回执。只有写入前的本地拒绝或 helper 的明确拒绝可判定 not_sent。 */
export class ClickFailure extends Error {
  readonly dispatched: 'not_sent' | 'possibly_sent'
  readonly code?: number
  readonly data?: unknown

  constructor(cause: unknown, beforeRequest = false) {
    const { code, data } = cause instanceof Error ? cause as Partial<RpcError> : {}
    const message = cause instanceof Error ? cause.message : String(cause)
    const notSent = beforeRequest || cause instanceof RequestNotWritten ||
      (data !== null && typeof data === 'object' && 'dispatched' in data && data.dispatched === 'not_sent')
    super(notSent ? message : `${message}; click outcome unknown, observe before further input`, { cause })
    this.name = 'ClickFailure'
    this.dispatched = notSent ? 'not_sent' : 'possibly_sent'
    this.code = code
    this.data = data
  }
}
