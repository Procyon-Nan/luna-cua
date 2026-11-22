import type { Session } from './session.js'
import type { ClickParams, Observation, Receipt, WindowSummary } from './types.js'
import { ClickFailure } from './click-failure.js'

export interface ViewOptions {
  tree?: boolean
  screenshot?: boolean
  documentText?: boolean
  maxWidth?: number
}

export type ViewClick = { element: string } | { x: number; y: number }

export interface DesktopWindow extends WindowSummary {
  activate(expectedForeground?: string): Promise<void>
  observe(options?: ViewOptions): Promise<WindowView>
}

export interface WindowView {
  readonly observation: Observation
  click(target: ViewClick): Promise<Receipt>
}

/** Bind only values returned by enumeration/observation, never fields edited by the caller. */
export function bindWindow(
  summary: WindowSummary,
  session: Pick<Session, 'activateWindow' | 'observe' | 'click'>,
  assertCurrent: () => void,
  revision: () => number,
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
      const image = screenshot ? observation.screenshots?.[0] : undefined
      const { id: screenshotId, width, height } = image ?? {}

      return {
        observation,
        async click(target: ViewClick) {
          // Session.click increments the input revision synchronously: concurrent calls
          // and a retry after an uncertain receipt both require a fresh observation.
          let params: ClickParams
          try {
            assertCurrent()
            if (version !== revision()) throw new Error('input or focus changed; observe the window again')
            if ('element' in target) {
              if ('x' in target || 'y' in target || !elements.has(target.element)) {
                throw new Error('select one element from this observation')
              }
              params = { observationId, elementId: target.element }
            } else {
              const { x, y } = target
              if (!screenshotId || width === undefined || height === undefined ||
                  !Number.isSafeInteger(x) || !Number.isSafeInteger(y) ||
                  x < 0 || y < 0 || x >= width || y >= height) {
                throw new Error('select a pixel inside the screenshot from this observation')
              }
              params = { observationId, screenshotId, point: { x, y } }
            }
          } catch (error) {
            throw new ClickFailure(error, true)
          }
          return session.click(params)
        },
      }
    },
  }
}
