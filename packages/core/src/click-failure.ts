import { RequestNotWritten, type RpcError } from './transport.js'

/** Only a local preflight failure or an explicit native rejection proves that no input was sent. */
export class ActionFailure extends Error {
  readonly dispatched: 'not_sent' | 'possibly_sent'
  readonly code?: number
  readonly data?: unknown

  constructor(cause: unknown, beforeRequest = false) {
    const { code, data } = cause instanceof Error ? cause as Partial<RpcError> : {}
    const message = cause instanceof Error ? cause.message : String(cause)
    const notSent = beforeRequest || cause instanceof RequestNotWritten ||
      (data !== null && typeof data === 'object' && 'dispatched' in data && data.dispatched === 'not_sent')
    super(notSent ? message : `${message}; input outcome unknown, observe before further input`, { cause })
    this.name = new.target.name
    this.dispatched = notSent ? 'not_sent' : 'possibly_sent'
    this.code = code
    this.data = data
  }
}

/** Existing callers can still distinguish click errors from other input errors. */
export class ClickFailure extends ActionFailure {}
