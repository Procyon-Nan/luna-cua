import type { Session } from './session.js'
import type { ClickParams, Observation, Point, Receipt, WindowSummary } from './types.js'
import { ActionFailure, ClickFailure } from './click-failure.js'

export interface ViewOptions {
  tree?: boolean
  screenshot?: boolean
  documentText?: boolean
  maxWidth?: number
}

export type ViewClick = ({ element: string } | Point) & { clickCount?: 1 | 2; expectApp?: string }
export interface ViewScroll extends Point { deltaX: number; deltaY: number }

export type ObservedInput =
  | { method: 'shell_open'; observationId: string; elementId: string }
  | ({ method: 'click' } & ClickParams)
  | { method: 'view_type'; observationId: string; text: string }
  | { method: 'view_press'; observationId: string; key: string }
  | { method: 'view_scroll'; observationId: string; screenshotId: string; point: Point; deltaX: number; deltaY: number }
  | { method: 'view_drag'; observationId: string; screenshotId: string; path: Point[] }

export interface DesktopWindow extends WindowSummary {
  activate(expectedForeground?: string): Promise<void>
  observe(options?: ViewOptions): Promise<WindowView>
}

export interface WindowView {
  readonly observation: Observation
  click(target: ViewClick): Promise<Receipt>
  type(text: string): Promise<Receipt>
  press(key: string): Promise<Receipt>
  scroll(target: ViewScroll): Promise<Receipt>
  drag(path: readonly Point[]): Promise<Receipt>
}

/** Bind only values returned by enumeration/observation, never fields edited by the caller. */
export function bindWindow(
  summary: WindowSummary,
  session: Pick<Session, 'activateWindow' | 'observe'>,
  assertCurrent: () => void,
  revision: () => number,
  dispatch: (input: ObservedInput) => Promise<Receipt>,
): DesktopWindow {
  const { windowId } = summary
  return {
    ...summary,
    async activate(expectedForeground) {
      assertCurrent()
      await session.activateWindow(windowId, expectedForeground)
    },
    async observe({ tree = false, screenshot = true, documentText, maxWidth }: ViewOptions = {}) {
      assertCurrent()
      if (!tree && !screenshot) throw new Error('select a screenshot, a tree, or both')
      const version = revision()
      const observation = await session.observe({
        windowId, includeTree: tree, includeScreenshot: screenshot, includeDocumentText: documentText, maxWidth,
      })
      assertCurrent()
      if (windowId !== observation.window.windowId) throw new Error('helper returned a different window')
      const { observationId } = observation
      const elements = new Set(tree ? Object.keys(observation.elements) : [])
      const keyboard = observation.keyboard
      const canPress = !!keyboard && elements.has(keyboard.element)
      const canType = canPress && keyboard?.canType === true
      const image = screenshot ? observation.screenshots?.[0] : undefined
      const { id: screenshotId, width, height } = image ?? {}
      function pixel({ x, y }: Point): Point {
        if (width === undefined || height === undefined ||
            !Number.isSafeInteger(x) || !Number.isSafeInteger(y) ||
            x < 0 || y < 0 || x >= width || y >= height) {
          throw new Error('select a pixel inside the screenshot from this observation')
        }
        return { x, y }
      }
      function frame() {
        if (!screenshotId) throw new Error('this action needs a screenshot from the observation')
        return screenshotId
      }

      // Validation and dispatch run synchronously up to the transport write, including the revision bump.
      // Once a request is written, only the receipt can classify its outcome.
      async function act(build: () => ObservedInput, Failure = ActionFailure) {
        let request: ObservedInput
        try {
          assertCurrent()
          if (version !== revision()) throw new Error('input or focus changed; observe the window again')
          request = build()
        } catch (error) {
          throw new Failure(error, true)
        }
        return dispatch(request)
      }

      return {
        observation,
        click: target => act(() => {
          if (!target || typeof target !== 'object') throw new Error('click expects {element} or {x,y}')
          const { clickCount, expectApp, ...location } = target
          if (clickCount !== undefined && clickCount !== 1 && clickCount !== 2)
            throw new Error('clickCount must be 1 or 2')
          if (expectApp !== undefined && (typeof expectApp !== 'string' || !expectApp.trim() || expectApp.length > 260))
            throw new Error('expectApp requires the exact installed app name')
          const fields = Object.keys(location).length
          const options = { clickCount, expectApp }
          if ('element' in location) {
            if (fields !== 1 || !elements.has(location.element)) {
              throw new Error('select one element from this observation')
            }
            return { method: 'click', observationId, elementId: location.element, ...options }
          }
          if (fields !== 2) throw new Error('click expects {element} or {x,y}')
          return { method: 'click', observationId, screenshotId: frame(), point: pixel(location), ...options }
        }, ClickFailure),
        type: text => act(() => {
          if (!canType) throw new Error('observe a focused writable text selection with tree:true before typing')
          if (typeof text !== 'string' || !text.length) throw new Error('type expects nonempty text')
          return { method: 'view_type', observationId, text }
        }),
        press: key => act(() => {
          if (!canPress) throw new Error('observe a focused keyboard target with tree:true before pressing a key')
          if (typeof key !== 'string' || !key.trim()) throw new Error('press expects a key or chord')
          return { method: 'view_press', observationId, key }
        }),
        scroll: target => act(() => {
          const { deltaX, deltaY } = target
          if (!Number.isSafeInteger(deltaX) || !Number.isSafeInteger(deltaY) || (!deltaX && !deltaY)) {
            throw new Error('scroll expects integer wheel notches and at least one nonzero delta')
          }
          return { method: 'view_scroll', observationId, screenshotId: frame(), point: pixel(target), deltaX, deltaY }
        }),
        drag: path => act(() => {
          if (!Array.isArray(path) || path.length < 2 || path.length > 256) throw new Error('drag expects 2 to 256 screenshot points')
          return { method: 'view_drag', observationId, screenshotId: frame(), path: Array.from(path, pixel) }
        }),
      }
    },
  }
}
