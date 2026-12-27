import { randomUUID } from 'node:crypto'
import timers from 'node:timers/promises'
import { resolveHelperPath } from '../locate.js'
import { ActionFailure, Session } from '../session.js'
import type { Annotation, AnnotationSource, GuideRequest, CursorStyle, DesktopScreenshot, Dispatched, DispatchEvent, Observation, Receipt } from '../types.js'
import type { DesktopWindow, ViewOptions, WindowView } from '../window.js'
import { ComputerKernel, type ComputerMode } from './kernel.js'
import { DesktopClient, observationOptions } from './desktop-client.js'
import { acquire, release, type DesktopHelper } from './desktop-helper.js'

const OBSERVATION_DELAY_MS = 100
const DESKTOP_DELAY_MS = 500

export type CellBlock =
  | { type: 'text'; text: string }
  | { type: 'image'; mediaType: string; data: string }
export interface CellResult {
  content: CellBlock[]
  /** A click or key press was dispatched. The host can prompt for verification. */
  sentClickOrKey?: true
  /** The remaining actions were skipped. Inspect the new image in a fresh model response. */
  interrupted?: true
}

export interface DesktopCellOptions {
  mode?: ComputerMode
  /** Share JavaScript bindings across sequential turns of the same agent. */
  environment?: DesktopEnvironment
  /** Reuse a native process across sequential cells. The helper owns its launch options. */
  helper?: DesktopHelper
  binaryPath?: string
  requestTimeoutMs?: number
  enableWrites?: boolean
  cursorStyle?: CursorStyle
  /** The host has authorized this session. Explicit application and URL denials still apply. */
  acceptDefaultApproval?: boolean
  onDispatch?: (event: DispatchEvent) => void
  onStop?: (phase: 'expired' | 'interrupted' | 'user_takeover') => void
}

// Keep image payloads on the host. Scripts receive only observation metadata.
function describe({ screenshots, ...observation }: Observation) {
  return { ...observation, screenshots: screenshots?.map(({ data, url, ...meta }) => meta) }
}

function viewOptions(value: unknown, cursorStyle: CursorStyle): ViewOptions {
  const options: ViewOptions = { cursorStyle, maxWidth: 0 }
  if (value == null) return options
  if (typeof value !== 'object' || Array.isArray(value)) throw new Error('expected an object')
  for (const [k, v] of Object.entries(value)) {
    if ((k !== 'tree' && k !== 'screenshot' && k !== 'documentText') || typeof v !== 'boolean') {
      throw new Error('invalid observe option: ' + k)
    }
    options[k] = v
  }
  return options
}

// QuickJS supplies JSON. The bound SDK method validates its argument and classifies preflight errors.
function applyViewAction(view: WindowView, method: string, arg: unknown): Promise<Receipt> {
  switch (method) {
    case 'click': case 'type': case 'press': case 'scroll': case 'drag':
      return Reflect.apply(view[method], view, [arg])
    default: throw new Error('unknown view action')
  }
}

function imageWriter(content: CellBlock[]) {
  let imageLeft = 8 * 1024 * 1024, filesLeft = 4
  return (shot: DesktopScreenshot, desktop = false) => {
    // Reserve the whole observation before adding any captions or images.
    const { mediaType, data, width, height, display, displayCount, overview } = shot
    const size = Buffer.byteLength(data, 'base64') + (overview ? Buffer.byteLength(overview.data, 'base64') : 0)
    const count = overview ? 2 : 1
    if (filesLeft < count || size > imageLeft) throw new Error('cell image limit reached')
    filesLeft -= count
    imageLeft -= size
    if (desktop) {
      const screen = display ? ' (display ' + display + ' of ' + displayCount + ')' : ''
      content.push({ type: 'text', text: `Screenshot: ${width} × ${height} px${screen}` })
    }
    content.push({ type: 'image', mediaType, data })
    if (overview) {
      content.push({ type: 'text', text: 'Other displays (numbered preview only). Observe a display before using its coordinates.' })
      content.push({ type: 'image', mediaType: overview.mediaType, data: overview.data })
    }
  }
}

function guideMarks({ target, annotations = [], text, step, waitFor }: GuideRequest): Annotation[] {
  const marks = annotations.map(mark => ({ ...mark }))
  if (target) {
    const { x, y, width, height } = target
    if ((width === undefined) !== (height === undefined)) throw new Error('Specify both width and height or neither')
    marks.unshift(width !== undefined && height !== undefined
      ? { type: 'rect', x, y, width, height }
      : { type: 'circle', x, y, radius: 16 })
  }
  if (marks[0]) {
    if (text) marks[0].label = text
    if (step !== undefined) marks[0].step = step
  } else if (text || waitFor || step !== undefined) {
    throw new Error('Specify a target for the guide step')
  }
  return marks
}

function windowSource(observation: Observation) {
  const screenshotId = observation.screenshots?.[0]?.id
  if (!screenshotId) throw new Error('Observe the window with a screenshot before annotating')
  return { observationId: observation.observationId, screenshotId }
}

const reserve = Symbol('reserve')
const detach = Symbol('detach')

/** A single script heap. All desktop resources belong to the attached cell. */
export class DesktopEnvironment {
  private kernel?: ComputerKernel
  private state: 'idle' | 'busy' | 'disposed' = 'idle'

  constructor(readonly mode: ComputerMode) {}

  get ready() { return !!this.kernel && !this.kernel.isClosed }

  // Reserve before starting the helper, but create QuickJS only after policy checks.
  [reserve](signal: AbortSignal) {
    if (this.state !== 'idle') throw new Error('Computer environment is ' + this.state)
    if (this.kernel?.isClosed) throw new Error('Computer environment is closed')
    this.state = 'busy'
    return async () => {
      this.kernel ??= await ComputerKernel.create(signal, this.mode)
      if (this.state === 'disposed' || this.kernel.isClosed) {
        this.kernel.dispose()
        throw new Error('Computer environment is closed')
      }
      return this.kernel
    }
  }

  [detach]() {
    if (this.state === 'busy') this.state = 'idle'
  }

  dispose() {
    this.state = 'disposed'
    this.kernel?.dispose()
  }
}

export class DesktopCell {
  private closing?: Promise<void>
  private readonly windows = new Map<string, DesktopWindow>()
  private readonly views = new Map<string, WindowView>()
  private apps = new Set<string>()
  private observeAfter = 0
  private readonly stopped = new AbortController()
  private interruption?: 'pointer_moved' | 'user_takeover' | 'observation_invalidated'

  get inputInterruption() { return this.interruption }
  // Only a verified action or the app we just launched can replace the focus baseline.
  private foreground?: string | null
  private launchedExecutable?: string

  private constructor(private session: Session, private kernel: ComputerKernel, private finish: (discard: boolean) => Promise<void>,
    private writes: boolean, private cursorStyle: CursorStyle, private desktop?: DesktopClient,
    private environment?: DesktopEnvironment) {}

  static open(config: DesktopCellOptions, turn: string, signal: AbortSignal) {
    return this.start(undefined, config, turn, signal)
  }

  static async start(session: Session | undefined, config: DesktopCellOptions, turn: string, signal: AbortSignal) {
    const { environment, helper } = config
    if (helper && (session || config.binaryPath || config.requestTimeoutMs !== undefined)) {
      throw new Error('Configure the native session on DesktopHelper')
    }
    const cancel = () => { void session?.dispose() }
    const unsubscribe: (() => void)[] = []
    const finish = async (discard: boolean) => {
      try {
        if (session && helper) await helper[release](discard)
        else await session?.dispose()
      } finally {
        for (const off of unsubscribe) off()
      }
    }
    let resume: (() => Promise<ComputerKernel>) | undefined
    let kernel: ComputerKernel | undefined
    try {
      signal.throwIfAborted()
      const mode = config.mode ?? environment?.mode ?? 'window'
      if (environment && mode !== environment.mode) throw new Error('Computer environment mode mismatch')
      if (mode !== 'window' && mode !== 'desktop') throw new Error('invalid computer mode: ' + mode)
      resume = environment?.[reserve](signal)
      const lease = helper && await helper[acquire](signal)
      if (lease) session = lease.session
      session ??= new Session({ binaryPath: config.binaryPath ?? resolveHelperPath(),
        parentPid: process.pid, requestTimeoutMs: config.requestTimeoutMs })
      signal.addEventListener('abort', cancel, { once: true })
      signal.throwIfAborted()
      if (config.onDispatch) unsubscribe.push(session.onDispatch(config.onDispatch))
      const { onStop } = config
      let cell: DesktopCell | undefined
      let taken = false
      unsubscribe.push(session.onState(phase => {
        if (phase === 'user_takeover') {
          taken = true
          if (cell) cell.interruption = phase
        }
        if (phase === 'expired' || phase === 'interrupted' || phase === 'user_takeover') {
          cell?.stopped.abort()
          onStop?.(phase)
        }
      }))
      const caps = await session.capabilities()
      if (!caps.desktopLease) throw new Error('script runtime requires desktopLease support')
      const required = mode === 'desktop' ? 'desktopScreenshotPixels' : 'observedActions'
      if (!caps[required]) throw new Error(mode + ' mode requires ' + required + ' support')
      signal.throwIfAborted()
      if (!caps.inputInterruption) throw new Error('script runtime requires inputInterruption support')
      if (lease?.reused) await session.startTurn(turn, { reloadPolicy: true })
      else await session.start(turn)
      const { policy } = await session.getPolicy()
      const defaultAccess = policy.defaultAppAccess ?? 'approve'
      const acceptApproval = defaultAccess === 'approve' && config.acceptDefaultApproval === true
      // A full-screen image cannot honor a window- or URL-specific restriction.
      if (mode === 'desktop' && (policy.enabled === false || (defaultAccess !== 'allow' && !acceptApproval) ||
          policy.aumids?.deny?.length || policy.allowBrowserAndComputerUse === false ||
          policy.browserUrlPolicy?.default === 'deny' || policy.browserUrlPolicy?.rules?.some(rule => rule.action === 'deny'))) {
        throw new Error('desktop mode requires unrestricted application and URL access')
      }
      if (acceptApproval) await session.setPolicy({ ...policy, defaultAppAccess: 'allow' })
      kernel = await (resume ? resume() : ComputerKernel.create(signal, mode))
      signal.throwIfAborted()
      cell = new DesktopCell(session, kernel, finish, config.enableWrites !== false, config.cursorStyle ?? 'hidden',
        mode === 'desktop' ? new DesktopClient(session, !!environment) : undefined, environment)
      if (taken) cell.interruption = 'user_takeover'
      return cell
    } catch (error) {
      kernel?.dispose()
      await finish(true)
      if (resume) environment?.[detach]()
      throw error
    } finally {
      signal.removeEventListener('abort', cancel)
    }
  }

  get isClosed() { return !!this.closing || this.kernel.isClosed || !this.session.alive }

  private async waitForObservation(signal: AbortSignal, delay = 0) {
    const until = performance.now() + delay
    for (;;) {
      const remaining = Math.max(this.observeAfter, until) - performance.now()
      if (remaining <= 0) return
      await timers.setTimeout(Math.ceil(remaining), undefined, {
        signal: AbortSignal.any([signal, this.stopped.signal]),
      })
    }
  }

  private assertWritable() {
    if (!this.writes) throw new Error('desktop writes are disabled')
    if (this.interruption) throw new Error('This call is read-only. Observe first and inspect the result before sending input.')
  }

  private foregroundForInput() {
    this.assertWritable()
    if (typeof this.foreground !== 'string') throw new Error('foreground changed, unavailable, or input stopped; this turn can only read back')
    return this.foreground
  }

  private updateWindows({ windows: current, foregroundId: focused, foregroundExecutable }: Awaited<ReturnType<Session['windowSnapshot']>>) {
    if (this.foreground === undefined) this.foreground = focused ?? undefined
    else if (this.foreground !== focused || this.launchedExecutable) {
      if (focused && this.launchedExecutable && foregroundExecutable?.toLowerCase() === this.launchedExecutable) {
        this.foreground = focused
        this.launchedExecutable = undefined
      } else if (this.foreground !== focused) {
        this.foreground = null
        // Windows can briefly have no visible foreground window during activation.
        if (focused) this.launchedExecutable = undefined
      }
    }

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

  private afterClick(receipt: Receipt) {
    if (receipt.dispatched === 'possibly_sent' || receipt.foregroundChanged) this.foreground = null
    else if (receipt.dispatched === 'sent' && receipt.handoffWindowId) this.foreground = receipt.handoffWindowId
  }

  private guiding = false
  private guideSource?: AnnotationSource

  /** Guide steps run on the host, outside the script execution deadline. */
  async guide(request: GuideRequest, signal: AbortSignal): Promise<CellResult> {
    signal.throwIfAborted()
    if (this.isClosed) throw new Error('desktop cell is closed')
    if (this.interruption === 'user_takeover') throw new Error('User took control. Stop this turn.')
    if (!this.guiding) {
      await this.session.startGuide()
      this.guiding = true
      this.interruption = undefined
    }
    const { waitFor = 'click', display, overview, timeoutMs } = request
    const annotations = guideMarks(request)
    const content: CellBlock[] = []
    const print = (text: string) => content.push({ type: 'text', text })
    const image = imageWriter(content)
    if (annotations.length) {
      if (display !== undefined || overview !== undefined) throw new Error('Observe a display separately before annotating it')
      if (!this.guideSource) throw new Error('Observe with an empty guide request and inspect the screenshot before guiding')
      const source = this.guideSource
      this.guideSource = undefined
      const cancel = () => { void this.session.dispose() }
      signal.throwIfAborted()
      signal.addEventListener('abort', cancel, { once: true })
      try {
        const { status } = await this.session.guideStep({ ...source, waitFor, annotations, timeoutMs })
        if (status === 'timeout') {
          print('Guide timed out. Annotations cleared. Stop and wait for the user to request another step.')
          return { content }
        }
        print('User interaction observed (' + waitFor + '). Inspect the new screenshot to verify the result.')
        this.observeAfter = performance.now() + OBSERVATION_DELAY_MS
      } finally {
        signal.removeEventListener('abort', cancel)
      }
    }
    this.guideSource = undefined
    await this.waitForObservation(signal)
    signal.throwIfAborted()
    if (this.desktop) {
      const shot = await this.session.captureDesktop({ display, overview, cursorStyle: this.cursorStyle })
      image(shot, true)
      this.guideSource = {}
    } else {
      if (display !== undefined || overview !== undefined) throw new Error('Display selection requires desktop mode')
      const { windows, foregroundId } = await this.session.windowSnapshot()
      const window = windows.find(w => w.windowId === foregroundId)
      if (!window) throw new Error('Ask the user to bring the target window to the foreground')
      const { observation } = await window.observe({ tree: false, screenshot: true, maxWidth: 0, cursorStyle: this.cursorStyle })
      const source = windowSource(observation)
      for (const shot of observation.screenshots ?? []) image(shot)
      this.guideSource = source
    }
    return { content }
  }

  async run(code: string, signal: AbortSignal): Promise<CellResult> {
    if (this.guiding) throw new Error('Guide mode is read-only for the rest of this turn')
    if (this.isClosed) throw new Error('desktop cell is closed')
    let observed = false
    // The latch outlives guest try/catch. Only the host can refresh after the script stops.
    let interrupted: Error | undefined
    const checkInterruption = () => {
      if (this.interruption === 'user_takeover') throw new Error('User took control. Stop and wait for an explicit request to continue.')
      if (interrupted) throw interrupted
    }
    checkInterruption()
    const result: CellResult = { content: [] }
    const { content } = result
    const receipts: string[] = []
    const stopForImage = (message: string): never => {
      result.interrupted = true
      interrupted = new Error(message + '\nRemaining operations skipped.')
      receipts.push(interrupted.message)
      throw interrupted
    }
    let lastReceipt = '', repetitions = 0
    const recordAction = (dispatched: Dispatched, message: string) => {
      // A lost acknowledgement can still mean the UI changed.
      if (dispatched !== 'not_sent') this.observeAfter = performance.now() + (this.desktop ? DESKTOP_DELAY_MS : OBSERVATION_DELAY_MS)
      if (lastReceipt === message) receipts[receipts.length - 1] = message + ' × ' + ++repetitions
      else { receipts.push(message); lastReceipt = message; repetitions = 1 }
    }
    let textLeft = 32_768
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
    const image = imageWriter(content)
    const invoke = async (method: string, [ref, arg, owner]: unknown[]) => {
      // Shutdown already releases held input. Preserve the original failure from the drag.
      if (method === 'cancelDrag' && !this.session.alive) return null
      checkInterruption()
      if (method === 'observe') {
        await this.waitForObservation(signal)
        checkInterruption()
      }
      check()
      const keyboard = method === 'type' || method === 'press'
      try {
        if (method === 'show') { print(ref); return null }
        if (method === 'clearAnnotations') return this.session.clearAnnotations()
        if (method === 'annotate') {
          if (this.desktop) {
            this.desktop.requireScreenshot()
            return await this.session.annotate(ref as Annotation[])
          }
          const view = this.views.get(String(ref))
          if (!view) throw new Error('view expired; observe the window again')
          return await this.session.annotate(arg as Annotation[], windowSource(view.observation))
        }
        if (this.desktop) {
          if (method === 'cancelDrag' && typeof ref === 'string') { await this.desktop.cancelOwnedDrag(ref); return null }
          if (method === 'desktopClose') { await this.desktop.close(); return null }
          if (method === 'desktopObserve') {
            const { options, wait, untilChanged } = observationOptions(ref)
            if (wait) this.kernel.allowWait(wait)
            const deadline = performance.now() + wait
            await this.waitForObservation(signal, untilChanged ? 0 : wait)
            checkInterruption()
            check()
            // Only compare against a frame delivered to the model.
            if (untilChanged && !observed && !this.interruption) {
              options.waitForChange = Math.max(0, Math.ceil(deadline - performance.now()))
            }
            const size = await this.desktop.observe(this.cursorStyle, shot => {
              check()
              image(shot, true)
            }, options)
            observed = true
            return size
          }
          if (method !== 'desktopInput' || typeof ref !== 'string') throw new Error('invalid desktop operation')
          const click = ref === 'click' || ref === 'doubleClick'
          if (observed && (this.interruption || click || ref === 'start')) {
            stopForImage('desktop ' + ref + ': not_sent. This screenshot has not reached the model yet.')
          }
          this.assertWritable()
          inputInFlight = 'desktop ' + ref
          await this.desktop.input(ref, arg, typeof owner === 'string' ? owner : undefined)
          if (click || ref === 'press') result.sentClickOrKey = true
          recordAction('sent', inputInFlight + ': sent')
          return null
        }
        if (method === 'apps') {
          const snapshot = await this.session.appSnapshot()
          check()
          const windows = new Map(this.updateWindows(snapshot).map(w => [w.windowId, w]))
          const { apps } = snapshot
          this.apps = new Set(apps.map(app => app.id))
          return apps.map(({ id, displayName, windowIds }) => ({ id, displayName,
            windows: windowIds.map(key => windows.get(key)!) }))
        }
        if (method === 'windows') {
          const current = await this.session.windowSnapshot()
          check()
          return this.updateWindows(current)
        }
        if (method === 'launch') {
          if (typeof ref !== 'string' || !this.apps.has(ref)) throw new Error('application expired; enumerate again')
          this.assertWritable()
          // A catalog launch can create the first foreground window on an empty desktop.
          if (this.foreground === null) throw new Error('foreground changed; this turn can only read back')
          inputInFlight = 'launch'
          const receipt = await this.session.launchApp(ref, this.foreground ?? null).catch(cause => { throw new ActionFailure(cause) })
          this.foreground ??= null
          this.launchedExecutable = receipt.executable?.toLowerCase()
          recordAction('sent', 'launch: sent; ' + receipt.displayName)
          return receipt
        }
        if (typeof ref !== 'string') throw new Error('invalid desktop reference')
        if (method === 'activate' || method === 'observe') {
          const w = this.windows.get(ref)
          if (!w) throw new Error('window expired; enumerate again')
          if (method === 'activate') {
            const expected = this.foregroundForInput()
            if (w.windowId === expected) {
              // An old focused flag cannot authorize taking focus back from another window.
              this.updateWindows(await this.session.windowSnapshot())
              if (this.foregroundForInput() !== w.windowId) throw new Error('foreground changed; enumerate windows again')
              recordAction('not_sent', 'already foreground: ' + w.windowId)
              return null
            }
            this.launchedExecutable = undefined
            inputInFlight = 'activate'
            await w.activate(expected)
            this.foreground = w.windowId
            recordAction('sent', 'activated: ' + w.windowId)
            return null
          }
          const view = await w.observe(viewOptions(arg, this.cursorStyle))
          check()
          for (const shot of view.observation.screenshots ?? []) image(shot)
          if (this.interruption && !view.observation.screenshots?.length) print(view.observation.tree)
          observed = true
          for (const [id, old] of this.views) if (old.observation.window.windowId === w.windowId) this.views.delete(id)
          if (this.views.size >= 4) this.views.delete(this.views.keys().next().value!)
          const viewRef = randomUUID()
          this.views.set(viewRef, view)
          return { ...describe(view.observation), ref: viewRef }
        }
        const view = this.views.get(ref)
        if (!view) throw new Error('view expired; observe the window again')
        if (method === 'showView') {
          // The model reads IDs from the formatted tree; keep image geometry ahead of long text.
          const { screenshots: images, elements, tree, documentText, ...meta } = describe(view.observation)
          print({ ...meta, screenshots: images, tree, documentText })
          return null
        }
        if (this.foregroundForInput() !== view.observation.window.windowId) throw new Error('activate this window and observe it before input')
        this.launchedExecutable = undefined
        inputInFlight = method
        const receipt = await applyViewAction(view, method, arg)
        if (receipt.dispatched === 'sent' && (method === 'click' || method === 'press')) result.sentClickOrKey = true
        if (method === 'click') this.afterClick(receipt)
        else if (receipt.foregroundChanged || (keyboard && receipt.dispatched === 'possibly_sent')) this.foreground = null
        recordAction(receipt.dispatched, method + ': ' + describeReceipt(receipt))
        return receipt
      } catch (error) {
        if (method === 'desktopObserve' || (method === 'desktopInput' && owner === undefined)) await this.desktop?.cancelDrag()
        const data = (error as { data?: { kind?: string; dispatched?: Dispatched } } | null)?.data
        const failure = error instanceof ActionFailure ? error : undefined
        if (failure) recordAction(failure.dispatched, (inputInFlight ?? method) + ': ' + failure.dispatched)
        const message = error instanceof Error ? error.message : String(error)
        if (data?.kind === 'pointer_moved' || data?.kind === 'user_takeover') {
          if (this.interruption !== 'user_takeover') this.interruption = data.kind
          this.views.clear()
          if (inputInFlight && !failure) {
            const sent = data.dispatched ?? 'possibly_sent'
            recordAction(sent, inputInFlight + ': ' + sent)
          }
          interrupted = new Error(message + ' Remaining operations skipped. Check prior effects before repeating any action.')
          throw interrupted
        }
        const focusChanged = data?.kind === 'foreground_changed' || data?.kind === 'keyboard_focus_changed'
        const uncertain = failure?.dispatched === 'possibly_sent'
        if (this.desktop) {
          if (this.interruption === 'user_takeover' || this.isClosed) throw error
          if (!focusChanged && !uncertain && data?.kind !== 'observation_invalidated') throw error
          this.interruption = 'observation_invalidated'
          if (method === 'desktopInput') {
            observed = false
            stopForImage(message)
          }
          interrupted = new Error(message + '\nObserve again before acting.')
          throw interrupted
        }
        if (focusChanged || (uncertain && (keyboard || method === 'click' || method === 'launch'))) {
          if (method === 'observe' && this.windows.get(ref as string)?.windowId !== this.foreground) {
            throw new Error('cannot capture a background window; request its tree or activate it first', { cause: error })
          }
          this.foreground = null
          this.launchedExecutable = undefined
        }
        throw error
      } finally { inputInFlight = undefined }
    }
    try {
      await this.kernel.run(code, invoke, signal)
      checkInterruption()
    } catch (error) {
      if (this.kernel.isClosed) await this.session.dispose()
      else await this.desktop?.cancelDrag()
      // Preserve completed dispatch evidence even when a later line of JS fails.
      if (inputInFlight) recordAction('possibly_sent', inputInFlight + ': possibly_sent; observe before further input')
      if (!result.interrupted || this.isClosed || this.interruption === 'user_takeover') {
        // A failed cell discards its images. The helper already advanced to the last one.
        if (this.desktop && observed && !this.interruption) {
          this.interruption = 'observation_invalidated'
          receipts.push('Screenshot not delivered. Observe again in a separate call.')
        }
        if (!receipts.length) throw error
        throw new Error(String(error) + '\n' + receipts.join('\n'), { cause: error })
      }
      if (!observed) {
        interrupted = undefined
        try {
          await invoke('desktopObserve', [])
          checkInterruption()
        } catch (cause) {
          throw new Error([...receipts, String(cause)].join('\n'), { cause })
        }
      }
      receipts.push('Inspect the screenshot before continuing.')
    }
    if (observed) this.interruption = undefined
    if (receipts.length) content.push({ type: 'text', text: receipts.join('\n') })
    if (!content.length) content.push({ type: 'text', text: 'Cell completed.' })
    return result
  }

  close({ discardHelper = false } = {}): Promise<void> {
    if (this.closing) return this.closing
    this.stopped.abort()
    const { environment } = this
    const interrupted = this.kernel.isRunning
    if (environment) this.kernel.endTurn()
    else this.kernel.dispose()
    this.windows.clear()
    this.views.clear()
    this.apps.clear()
    this.closing = this.finish(discardHelper || interrupted).then(
      () => environment?.[detach](),
      error => { environment?.dispose(); throw error },
    )
    return this.closing
  }
}

function describeReceipt(receipt: Receipt) {
  const window = receipt.handoffWindowId ? '; verified foreground: ' + receipt.handoffWindowId
    : receipt.availableWindowId ? '; verified background candidate: ' + receipt.availableWindowId : ''
  return receipt.dispatched + window + (receipt.warning ? '; ' + receipt.warning : '')
}
