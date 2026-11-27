/**
 * 管理 helper 会话，按调用顺序执行 UI 自动化和输入请求。
 * 回合结束时释放输入状态；下一回合重新建立会话和观察。
 */

import { Session } from './session.js'
import { resolveHelperPath } from './locate.js'
import type {
  AppSummary,
  AudioParams,
  ClickParams,
  DesktopCaptureParams,
  DesktopDragParams,
  DesktopPointerParams,
  DispatchEvent,
  DragHandle,
  DragParams,
  KeyParams,
  LaunchReceipt,
  MouseButton,
  Observation,
  ObserveParams,
  PasteParams,
  Policy,
  PolicyState,
  ScrollParams,
  SetValueParams,
  Stability,
  TypeParams,
  WaitParams,
  WindowSummary,
} from './types.js'

/** 工具可调用的公开动作；进程生命周期由服务单独管理。 */
export interface ComputerUseActions extends Pick<ComputerUseService,
  | 'listWindows' | 'listApps' | 'launchApp' | 'activateWindow'
  | 'getPolicy' | 'setPolicy' | 'approveApp' | 'startTurn' | 'endTurn'
  | 'observe' | 'waitForStable' | 'click' | 'typeText' | 'pressKey' | 'scroll' | 'setValue' | 'drag' | 'paste'
  | 'startAudioRecording' | 'stopAudioRecording' | 'captureDesktop' | 'suppressSystemCursor' | 'restoreSystemCursor'
  | 'startOverlay' | 'stopOverlay' | 'overlayCursor' | 'overlayPill'
  | 'desktopClick' | 'desktopMove' | 'desktopScroll' | 'desktopDrag' | 'desktopMouseDown' | 'desktopMouseUp'
  | 'desktopTypeText' | 'desktopPressKey' | 'desktopPaste' | 'desktopCancel' | 'desktopClose' | 'desktopDragHandle'
> {}

export interface ComputerUseServiceOptions {
  /** helper 路径。省略时按 `resolveHelperPath` 查找。 */
  binaryPath?: string
  /** 订阅原生输入派发事件。 */
  onDispatch?: (event: DispatchEvent) => void
  /** 监听底层错误。 */
  onError?: (error: Error) => void
  /** 单个请求超时。默认 60 秒。 */
  requestTimeoutMs?: number
}

export class ComputerUseService {
  private session: Session | null = null
  /** 串行化用的队列尾。每次调用接在上一次之后。 */
  private queue: Promise<unknown> = Promise.resolve()
  private disposed = false

  constructor(private readonly options: ComputerUseServiceOptions = {}) {}

  get epoch(): number | null {
    return this.session?.epoch ?? null
  }

  // ---------------------------------------------------------------- lifecycle

  /**
   * 拿到可用会话，必要时启动 helper。
   *
   * 启动是幂等的：并发调用共享同一次启动。
   */
  private async ensureSession(): Promise<Session> {
    if (this.disposed) throw new Error('computer-use service has been disposed')
    if (this.session?.alive) return this.session

    const binaryPath = this.options.binaryPath ?? resolveHelperPath()
    const session = new Session({
      binaryPath,
      parentPid: process.pid,
      requestTimeoutMs: this.options.requestTimeoutMs,
    })
    this.session = session
    if (this.options.onDispatch) {
      session.onDispatch(this.options.onDispatch)
    }
    if (this.options.onError) {
      session.onError(this.options.onError)
    }
    try {
      await session.start()
      if (this.disposed) throw new Error('computer-use service has been disposed')
    } catch (error) {
      if (this.session === session) this.session = null
      await session.dispose()
      throw error
    }
    return session
  }

  /** 释放物理状态并结束当前会话。回合结束时调用。 */
  release(): Promise<void> {
    // 与已提交的操作保持顺序。下一次工具调用必须取得一个新的已启动会话。
    const released = this.queue.then(async () => {
      const session = this.session
      this.session = null
      if (session) {
        try {
          if (session.alive) await session.end()
        } finally {
          await session.dispose()
        }
      }
    })
    this.queue = released.catch(() => undefined)
    return released
  }

  async dispose(): Promise<void> {
    this.disposed = true
    const session = this.session
    this.session = null
    if (session) await session.dispose()
  }

  /**
   * 串行执行。所有方法都经过这里，避免并发访问 UIA 与输入通道。
   *
   * 前一个请求失败后，队列仍继续执行后续请求。
   */
  private run<T>(task: (session: Session) => Promise<T>): Promise<T> {
    const next = this.queue.then(async () => task(await this.ensureSession()))
    this.queue = next.catch(() => undefined)
    return next
  }

  // ---------------------------------------------------------------- actions

  listWindows(): Promise<WindowSummary[]> {
    return this.run((s) => s.listWindows())
  }

  listApps(): Promise<AppSummary[]> {
    return this.run((s) => s.listApps())
  }

  activateWindow(windowId: string): Promise<void> {
    return this.run((s) => s.activateWindow(windowId))
  }

  launchApp(app: string): Promise<LaunchReceipt> {
    return this.run((s) => s.launchApp(app))
  }

  // ---------------------------------------------------------------- policy

  getPolicy(): Promise<PolicyState> {
    return this.run((s) => s.getPolicy())
  }

  setPolicy(policy: Policy): Promise<PolicyState> {
    return this.run((s) => s.setPolicy(policy))
  }

  approveApp(
    app: string,
    persistent = false,
  ): Promise<{ app: string; persistent: boolean; downgraded: boolean }> {
    return this.run((s) => s.approveApp(app, persistent))
  }

  // ---------------------------------------------------------------- turn

  /**
   * 开始新回合。释放上一个回合的物理状态。
   *
   * 与 `release()` 的区别：`release` 结束会话，`startTurn` 只切换回合边界。
   */
  startTurn(turnId?: string): Promise<{ turnId: string; epoch: number }> {
    return this.run((s) => s.startTurn(turnId))
  }

  endTurn(): Promise<{ ok: true; wasActive: boolean }> {
    return this.run((s) => s.endTurn())
  }

  observe(params: ObserveParams): Promise<Observation> {
    return this.run((s) => s.observe(params))
  }

  waitForStable(params: WaitParams): Promise<Stability> {
    return this.run((s) => s.waitForStable(params))
  }

  click(params: ClickParams) {
    return this.run((s) => s.click(params))
  }

  typeText(params: TypeParams) {
    return this.run((s) => s.typeText(params))
  }

  pressKey(params: KeyParams) {
    return this.run((s) => s.pressKey(params))
  }

  scroll(params: ScrollParams) {
    return this.run((s) => s.scroll(params))
  }

  setValue(params: SetValueParams) {
    return this.run((s) => s.setValue(params))
  }

  drag(params: DragParams) {
    return this.run((s) => s.drag(params))
  }

  paste(params: PasteParams) {
    return this.run((s) => s.paste(params))
  }

  startAudioRecording(params: AudioParams = {}) {
    return this.run((s) => s.startAudioRecording(params))
  }

  stopAudioRecording() {
    return this.run((s) => s.stopAudioRecording())
  }

  captureDesktop(params: DesktopCaptureParams = {}) {
    return this.run((s) => s.captureDesktop(params))
  }

  suppressSystemCursor() {
    return this.run((s) => s.suppressSystemCursor())
  }

  restoreSystemCursor() {
    return this.run((s) => s.restoreSystemCursor())
  }

  startOverlay() {
    return this.run((s) => s.startOverlay())
  }

  stopOverlay() {
    return this.run((s) => s.stopOverlay())
  }

  overlayCursor(params: { x: number; y: number; pressed?: boolean; pulse?: boolean }) {
    return this.run((s) => s.overlayCursor(params))
  }

  overlayPill(params: { text?: string } = {}) {
    return this.run((s) => s.overlayPill(params))
  }

  desktopClick(params: DesktopPointerParams) {
    return this.run((s) => s.desktopClick(params))
  }

  desktopMove(params: DesktopPointerParams) {
    return this.run((s) => s.desktopMove(params))
  }

  desktopScroll(
    params: DesktopPointerParams & {
      deltaX?: number
      deltaY?: number
    },
  ) {
    return this.run((s) => s.desktopScroll(params))
  }

  desktopDrag(params: DesktopDragParams) {
    return this.run((s) => s.desktopDrag(params))
  }

  desktopMouseDown(params: DesktopPointerParams) {
    return this.run((s) => s.desktopMouseDown(params))
  }

  desktopMouseUp(params: { button?: MouseButton } = {}) {
    return this.run((s) => s.desktopMouseUp(params))
  }

  desktopTypeText(params: { text: string }) {
    return this.run((s) => s.desktopTypeText(params))
  }

  desktopPressKey(params: { key: string }) {
    return this.run((s) => s.desktopPressKey(params))
  }

  desktopPaste(params: { text: string }) {
    return this.run((s) => s.desktopPaste(params))
  }

  desktopCancel() {
    return this.run((s) => s.desktopCancel())
  }

  desktopClose() {
    return this.run((s) => s.desktopClose())
  }

  /**
   * 拖拽句柄记录手势阶段，各阶段的输入请求经服务队列按序执行。
   */
  desktopDragHandle(button: MouseButton = 'left'): DragHandle {
    let state: 'idle' | 'starting' | 'dragging' | 'ended' = 'idle'
    return {
      start: async point => {
        if (state !== 'idle') throw new Error('drag handle can only be started once')
        state = 'starting'
        const receipt = await this.desktopMouseDown({ point, button })
        state = 'dragging'
        return receipt
      },
      move_to: async point => {
        if (state !== 'dragging') throw new Error('drag handle must be started before moving')
        return this.desktopMove({ point, button })
      },
      end: async () => {
        if (state !== 'dragging') throw new Error('drag handle must be started before ending')
        state = 'ended'
        return this.desktopMouseUp({ button })
      },
    }
  }
}
