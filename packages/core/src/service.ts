/**
 * 服务层：持有 helper 进程，把工具调用串行化，管理回合边界。
 *
 * 三条职责，都不适合放进工具定义里：
 *
 * 1. **进程生命周期**。helper 是独立进程，启动、崩溃检测、重启都在这里。
 * 2. **串行化**。UIA 与输入都必须单线程访问；并发调用排队而不是并行。
 * 3. **回合边界**。对话回合结束时释放物理状态（按住的鼠标键、进行中的拖拽），
 *    并让下一次调用重新观察——旧 observationId 跨回合不可复用。
 */

import { Session } from './session.js'
import { resolveHelperPath } from './locate.js'
import type {
  AppSummary,
  Audio,
  AudioParams,
  Bounds,
  ClickParams,
  DesktopCaptureParams,
  DesktopDragParams,
  DesktopPointParams,
  DesktopReceipt,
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
  Receipt,
  Screenshot,
  ScrollParams,
  SetValueParams,
  Stability,
  TypeParams,
  WindowSummary,
} from './types.js'

/** 工具调用需要的动作子集。显式列出而不是转发整个 Session。 */
export interface ComputerUseActions {
  listWindows(): Promise<WindowSummary[]>
  listApps(): Promise<AppSummary[]>
  launchApp(app: string): Promise<LaunchReceipt>
  activateWindow(windowId: string): Promise<void>
  getPolicy(): Promise<PolicyState>
  setPolicy(policy: Policy): Promise<PolicyState>
  approveApp(
    app: string,
    persistent?: boolean,
  ): Promise<{ app: string; persistent: boolean; downgraded: boolean }>
  startTurn(turnId?: string): Promise<{ turnId: string; epoch: number }>
  endTurn(): Promise<{ ok: true; wasActive: boolean }>
  observe(params: ObserveParams): Promise<Observation>
  waitForStable(params: {
    windowId: string
    timeoutMs?: number
    stableSamples?: number
  }): Promise<Stability>
  click(params: ClickParams): Promise<Receipt>
  typeText(params: TypeParams): Promise<Receipt>
  pressKey(params: KeyParams): Promise<Receipt>
  scroll(params: ScrollParams): Promise<Receipt>
  setValue(params: SetValueParams): Promise<Receipt>
  drag(params: DragParams): Promise<Receipt>
  paste(params: PasteParams): Promise<Receipt>
  startAudioRecording(params?: AudioParams): Promise<{
    recording: boolean
    maxDurationMs: number
  }>
  stopAudioRecording(): Promise<Audio>
  captureDesktop(
    params?: DesktopCaptureParams,
  ): Promise<Screenshot>
  suppressSystemCursor(): Promise<{ suppressed: boolean; childPid?: number }>
  restoreSystemCursor(): Promise<{ suppressed: boolean }>
  startOverlay(): Promise<{
    overlay: boolean
    pid: number
    bounds: Bounds
  }>
  stopOverlay(): Promise<{ overlay: boolean }>
  overlayCursor(params: {
    x: number
    y: number
    pressed?: boolean
    pulse?: boolean
  }): Promise<{ overlay: boolean; x: number; y: number }>
  overlayPill(params?: {
    text?: string
  }): Promise<{ overlay: boolean; visible: boolean }>
  desktopClick(
    params: DesktopPointParams,
  ): Promise<DesktopReceipt>
  desktopMove(
    params: DesktopPointParams,
  ): Promise<DesktopReceipt>
  desktopScroll(
    params: DesktopPointParams & {
      deltaX?: number
      deltaY?: number
    },
  ): Promise<DesktopReceipt>
  desktopDrag(
    params: DesktopDragParams,
  ): Promise<DesktopReceipt>
  desktopMouseDown(
    params: DesktopPointParams,
  ): Promise<DesktopReceipt>
  desktopMouseUp(params?: {
    button?: MouseButton
  }): Promise<DesktopReceipt>
  desktopTypeText(params: { text: string }): Promise<DesktopReceipt>
  desktopPressKey(params: { key: string }): Promise<DesktopReceipt>
  desktopPaste(params: { text: string }): Promise<DesktopReceipt>
  desktopCancel(): Promise<{ ok: boolean }>
  desktopClose(): Promise<{ ok: boolean; stopped: boolean }>
  desktopDragHandle(
    button?: MouseButton,
  ): DragHandle
}

export interface ComputerUseServiceOptions {
  /** helper 路径。省略时按 `resolveHelperPath` 查找。 */
  binaryPath?: string
  /** 监听派发事件。桌宠在这里接入。 */
  onDispatch?: (event: DispatchEvent) => void
  /** 监听底层错误。 */
  onError?: (error: Error) => void
  /** 单个请求超时。默认 60 秒。 */
  requestTimeoutMs?: number
}

export class ComputerUseService implements ComputerUseActions {
  private readonly options: ComputerUseServiceOptions
  private session: Session | null = null
  /** 串行化用的队列尾。每次调用接在上一次之后。 */
  private queue: Promise<unknown> = Promise.resolve()
  private disposed = false

  constructor(options: ComputerUseServiceOptions = {}) {
    this.options = options
  }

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
    if (this.options.onDispatch) {
      session.onDispatch(this.options.onDispatch)
    }
    if (this.options.onError) {
      session.onError(this.options.onError)
    }
    await session.capabilities()
    await session.start()
    this.session = session
    return session
  }

  /** 释放物理状态并结束当前会话。回合结束时调用。 */
  async release(): Promise<void> {
    const session = this.session
    if (!session) return
    try {
      await session.end()
    } catch {
      // helper 已经退出时 end 会失败；物理状态随进程收尾一并释放。
    }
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
   * 不用互斥锁：队列尾就是锁，失败不会污染后续调用。
   */
  private run<T>(task: (session: Session) => Promise<T>): Promise<T> {
    const next = this.queue.then(
      async () => task(await this.ensureSession()),
      // 前一个任务失败不影响后面的任务。
      async () => task(await this.ensureSession()),
    )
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

  /**
   * 观察窗口。窗口最小化时先恢复再观察。
   *
   * 最小化的窗口读不出有意义的边界，而恢复它是观察的前置条件，不是需要
   * 模型决策的事。恢复失败才把 `-32005` 交给调用方。
   */
  async observe(params: ObserveParams): Promise<Observation> {
    try {
      return await this.run((s) => s.observe(params))
    } catch (error) {
      const code = (error as { code?: number }).code
      // -32005 window_minimized
      if (code !== -32005) throw error
      await this.run((s) => s.activateWindow(params.windowId))
      return this.run((s) => s.observe(params))
    }
  }

  waitForStable(params: {
    windowId: string
    timeoutMs?: number
    stableSamples?: number
  }): Promise<Stability> {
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

  desktopClick(params: DesktopPointParams) {
    return this.run((s) => s.desktopClick(params))
  }

  desktopMove(params: DesktopPointParams) {
    return this.run((s) => s.desktopMove(params))
  }

  desktopScroll(
    params: DesktopPointParams & {
      deltaX?: number
      deltaY?: number
    },
  ) {
    return this.run((s) => s.desktopScroll(params))
  }

  desktopDrag(params: DesktopDragParams) {
    return this.run((s) => s.desktopDrag(params))
  }

  desktopMouseDown(params: DesktopPointParams) {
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
   * 拖拽句柄。状态机放在这里而不是 `Session` 上：每次调用都要经过 `run()`
   * 的会话保障与串行化，否则句柄会在 helper 重启后继续往死进程发请求。
   */
  desktopDragHandle(button: MouseButton = 'left') {
    let state: 'idle' | 'dragging' | 'ended' = 'idle'
    return {
      start: async (point: { x: number; y: number }) => {
        if (state !== 'idle') throw new Error('drag handle can only be started once')
        state = 'starting' as 'idle'
        const receipt = await this.desktopMouseDown({ point, button })
        state = 'dragging'
        return receipt
      },
      move_to: async (point: { x: number; y: number }) => {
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