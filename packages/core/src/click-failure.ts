import { RequestNotWritten, type RpcError } from './transport.js'

/** Only a local preflight failure or an explicit native rejection proves that no input was sent. */
export class ActionFailure extends Error {
  readonly dispatched: 'not_sent' | 'possibly_sent' | 'sent'
  readonly code?: number
  readonly data?: unknown

  constructor(cause: unknown, beforeRequest = false) {
    const { code, data } = cause instanceof Error ? cause as Partial<RpcError> : {}
    const message = cause instanceof Error ? cause.message : String(cause)
    let dispatched: ActionFailure['dispatched'] = 'possibly_sent'
    if (beforeRequest || cause instanceof RequestNotWritten) dispatched = 'not_sent'
    else if (data !== null && typeof data === 'object' && 'dispatched' in data &&
             (data.dispatched === 'not_sent' || data.dispatched === 'sent')) dispatched = data.dispatched
    super(dispatched === 'possibly_sent' ? `${message}; input outcome unknown, observe before further input` : message, { cause })
    this.name = new.target.name
    this.dispatched = dispatched
    this.code = code
    this.data = data
  }
}

/** Existing callers can still distinguish click errors from other input errors. */
export class ClickFailure extends ActionFailure {}
