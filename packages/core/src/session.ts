/**
 * 会话客户端：管理 helper 连接，并为协议请求提供 TypeScript 接口。
 * 窗口控件操作绑定产生它的观察；会话结束后窗口引用失效。
 * 收到 possibly_sent 时，调用方须先读回界面状态再决定下一步。
 */

import { RequestNotWritten, Transport, type TransportOptions } from './transport.js'
import { ActionFailure, ClickFailure } from './click-failure.js'
export { ActionFailure, ClickFailure } from './click-failure.js'
import { bindWindow, type DesktopWindow, type ObservedInput } from './window.js'
import type {
  Annotation,
  AnnotationSource,
  GuideWait,
  AppSummary,
  ApprovalRequest,
  Audio,
  Bounds,
  AudioParams,
  DesktopCaptureParams,
  DesktopScreenshot,
  DesktopDragParams,
  DesktopPointerParams,
  DesktopReceipt,
  Capabilities,
  ClickParams,
  DispatchEvent,
  DragParams,
  KeyParams,
  LaunchReceipt,
  MouseButton,
  Observation,
  ObserveParams,
  Policy,
  PolicyState,
  PasteParams,
  Receipt,
  Screenshot,
  ScrollParams,
  SecondaryActionParams,
  SetValueParams,
  Stability,
  StatePhase,
  TypeParams,
  WaitParams,
  WindowRef,
  WindowSummary,
} from './types.js'

export type SessionOptions = TransportOptions
export type ApproveAction = (request: ApprovalRequest, method: string, target: string) => Promise<void>

function mediaUrl({ mediaType, data }: Pick<Screenshot, 'mediaType' | 'data'>) {
  return 'data:' + mediaType + ';base64,' + data
}

type WindowList = { windows: WindowSummary[]; foregroundId?: string | null; foregroundExecutable?: string | null }
type AppCatalog = WindowList & { apps: (AppSummary & { windowIds: string[] })[] }

/** One Session owns one helper process. */
export class Session {
  private readonly transport: Transport
  private handshake?: Promise<Capabilities>
  private helper?: Capabilities
  private generation = 0
  private activeGeneration?: number
  private inputRevision = 0
  private closing?: Promise<void>
  private approve?: ApproveAction

  /** Scoped to the serialized cell; the guest never receives this capability. */
  async withApproval<T>(approve: ApproveAction | undefined, run: () => Promise<T>): Promise<T> {
    if (this.approve) throw new Error('another cell owns application approval')
    this.approve = approve
    try { return await run() } finally { this.approve = undefined }
  }

  constructor(options: SessionOptions) {
    this.transport = new Transport(options)
    this.onState(phase => {
      if (phase === 'expired' || phase === 'interrupted') this.generation++
      if (phase === 'user_takeover') this.inputRevision++
    })
  }

  /** helper 的进程世代。每次重启都变。 */
  get epoch(): number | null {
    return this.helper?.epoch ?? null
  }

  get alive(): boolean {
    return !this.closing && this.transport.alive
  }

  /**
   * 订阅派发事件。
   *
   * 这是桌宠的接入点：事件在 helper 调用 OS 输入 API 那一刻产生，
   * 客户端只做转发。
   */
  onDispatch(listener: (event: DispatchEvent) => void): () => void {
    const handler = (params: unknown) => listener(params as DispatchEvent)
    this.transport.on('event.dispatch', handler)
    return () => this.transport.off('event.dispatch', handler)
  }

  /** 订阅状态事件。 */
  onState(listener: (phase: StatePhase) => void): () => void {
    const handler = (params: unknown) => {
      const phase = (params as { phase?: StatePhase })?.phase
      if (phase) listener(phase)
    }
    this.transport.on('event.state', handler)
    return () => this.transport.off('event.state', handler)
  }

  /**
   * 订阅连接错误和 helper 异常退出事件。
   */
  onError(listener: (error: Error) => void): () => void {
    const onClosed = (error: Error, normal?: boolean) => {
      if (!normal) listener(error)
    }
    this.transport.on('closed', onClosed)
    this.transport.on('protocolError', listener)
    return () => {
      this.transport.off('closed', onClosed)
      this.transport.off('protocolError', listener)
    }
  }

  capabilities(): Promise<Capabilities> {
    return this.handshake ??= this.transport.request<Capabilities>('capabilities').then(caps => {
      if (caps?.protocolVersion !== 2) {
        throw new Error(`incompatible luna-cua helper: expected protocol 2, received ${caps?.protocolVersion ?? 'unversioned'}`)
      }
      this.helper = { ...caps }
      return caps
    })
  }

  private async request<T>(method: string, params: unknown = {}, timeoutMs?: number): Promise<T> {
    if (this.closing) throw new RequestNotWritten('session is closing')
    if (!this.helper) {
      const generation = this.generation
      try {
        await this.capabilities()
      } catch (cause) {
        throw new RequestNotWritten(cause instanceof Error ? cause.message : String(cause), { cause })
      }
      if (this.generation !== generation) throw new RequestNotWritten('session or turn ended before request')
    }
    const approve = this.approve
    const generation = this.generation
    const revision = this.inputRevision
    try {
      return await this.transport.request<T>(method, params, timeoutMs)
    } catch (error) {
      const failure = error as { code?: number; data?: { kind?: string; dispatched?: string; approvalId?: string; approvalRequest?: ApprovalRequest } }
      const request = failure.data?.approvalRequest
      if (!approve || failure.code !== -32012 || failure.data?.kind !== 'approval_required' ||
          failure.data.dispatched !== 'not_sent' || !failure.data.approvalId || !request || typeof request.app !== 'string' || !request.app ||
          !params || typeof params !== 'object') throw error
      const target = 'windowId' in params ? params.windowId : 'observationId' in params ? params.observationId : undefined
      try {
        await approve(request, method, typeof target === 'string' ? target : '')
      } catch (cause) {
        throw new RequestNotWritten(cause instanceof Error ? cause.message : String(cause), { cause })
      }
      if (this.approve !== approve || this.closing || this.generation !== generation || this.inputRevision !== revision) {
        throw new RequestNotWritten('desktop request changed while waiting for application approval')
      }
      // A single retry of the refused RPC with the original IDs and foreground preconditions.
      // The helper rechecks the app identity and never stores this grant for another request.
      return this.transport.request<T>(method, { ...params, approvalId: failure.data.approvalId }, timeoutMs)
    }
  }

  private input<T>(method: string, params?: unknown): Promise<T> {
    this.inputRevision++
    return this.request<T>(method, params)
  }

  private async open<T>(method: string, params: object): Promise<T> {
    const generation = ++this.generation
    const result = await this.request<T>(method, params)
    if (this.generation === generation) this.activeGeneration = generation
    return result
  }

  // ---------------------------------------------------------------- session

  async start(sessionId?: string): Promise<{ sessionId: string; epoch: number }> {
    return this.open('session.start', sessionId ? { sessionId } : {})
  }

  async end(): Promise<void> {
    this.generation++
    await this.request('session.end')
  }

  /** 等同物理 Escape，并让 helper 以 130 退出。 */
  async interrupt(): Promise<void> {
    this.generation++
    await this.request('interrupt')
  }

  // ---------------------------------------------------------------- discovery

  async listWindows(): Promise<WindowSummary[]> {
    return (await this.request<WindowList>('list_windows')).windows
  }

  /** 从实际枚举结果绑定窗口；引用在会话或回合结束时失效。 */
  async windows(): Promise<DesktopWindow[]> {
    return (await this.windowSnapshot()).windows
  }

  windowSnapshot() {
    return this.bindSnapshot<WindowList>('list_windows')
  }

  appSnapshot() {
    return this.bindSnapshot<AppCatalog>('list_apps')
  }

  /** Bind the windows from this response to the turn that requested it. */
  private async bindSnapshot<T extends WindowList>(method: 'list_windows' | 'list_apps') {
    const generation = this.generation
    const assertCurrent = () => {
      if (generation !== this.generation || generation !== this.activeGeneration || !this.alive) {
        throw new Error('window requires an active session or turn')
      }
    }
    assertCurrent()
    const { windows, ...rest } = await this.request<T>(method)
    assertCurrent()
    if (!Array.isArray(windows)) throw new Error(method + ' requires a Windows helper that returns window summaries')
    const { foregroundId = windows.find(w => w.focused)?.windowId ?? null } = rest
    return { ...rest, foregroundId,
      windows: windows.map(summary => bindWindow(summary, this, assertCurrent,
        () => this.inputRevision, input => this.observedInput(input))) }
  }

  async listApps(): Promise<AppSummary[]> {
    const result = await this.request<{ apps: AppSummary[] }>('list_apps')
    return result.apps
  }

  async getWindow(windowId: string): Promise<WindowRef & { className?: string }> {
    return this.request('get_window', { windowId })
  }

  /**
   * 启动一个应用，返回启动前校验到的身份。
   *
   * 服务端在启动前做三件事：解析完整路径、读版本资源与签名、过策略。任何一步
   * 不通过都会在应用启动**之前**返回错误。
   */
  async launchApp(app: string, expectedForeground?: string | null): Promise<LaunchReceipt> {
    return this.input<LaunchReceipt>('launch_app', { app, expectedForeground })
  }

  // ---------------------------------------------------------------- policy

  async getPolicy(): Promise<PolicyState> {
    return this.request<PolicyState>('policy.get')
  }

  /** 替换策略。旧审批票据一并作废。 */
  async setPolicy(policy: Policy): Promise<PolicyState> {
    return this.request<PolicyState>('policy.set', { policy })
  }

  /**
   * 记一次审批。
   *
   * `persistent` 只在策略允许「一直允许」时生效；否则返回 `persistent: false`
   * 且 `downgraded: true`，票据只覆盖一次调用。
   */
  async approveApp(
    app: string,
    persistent = false,
  ): Promise<{ app: string; persistent: boolean; downgraded: boolean }> {
    return this.request('policy.approve', { app, persistent })
  }

  // ---------------------------------------------------------------- turn

  /** 开始新回合。旧回合按住未放的键、覆盖层、光标抑制会先释放。 */
  async startTurn(turnId?: string, options?: { reloadPolicy?: boolean }): Promise<{ turnId: string; epoch: number }> {
    if (options?.reloadPolicy && (await this.capabilities()).isolatedTurns !== true) {
      throw new Error('helper cannot reload policy between turns')
    }
    return this.open('turn.start', { turnId, reloadPolicy: options?.reloadPolicy })
  }

  /**
   * 结束当前回合。
   *
   * 每个回合独立管理鼠标按键、覆盖层和系统光标；回合结束时释放这些资源。
   */
  async endTurn(): Promise<{ ok: true; wasActive: boolean }> {
    this.generation++
    return this.request('turn.end')
  }

  async activateWindow(windowId: string, expectedForeground?: string): Promise<void> {
    await this.input('activate_window', { windowId, expectedForeground })
  }

  // ---------------------------------------------------------------- observe

  async observe(params: ObserveParams): Promise<Observation> {
    const observation = await this.request<Observation>('observe', params)
    for (const shot of observation.screenshots ?? []) shot.url = mediaUrl(shot)
    return observation
  }

  async waitForStable(params: WaitParams): Promise<Stability> {
    return this.request<Stability>('wait_for_stable', params)
  }

  // ---------------------------------------------------------------- actions

  private async observedInput({ method, ...params }: ObservedInput): Promise<Receipt> {
    if (method === 'click' && 'expectApp' in params && params.expectApp !== undefined && this.helper?.foregroundHandoff !== true)
      throw new ClickFailure('helper does not support foreground handoff', true)
    if (method !== 'click' && this.helper?.observedActions !== true) {
      throw new ActionFailure('helper does not support observed window actions', true)
    }
    try {
      const receipt = await this.input<Receipt>(method, params)
      if (!receipt || !['sent', 'not_sent', 'possibly_sent'].includes(receipt.dispatched)) {
        throw new Error(`helper returned an invalid ${method} receipt`)
      }
      return receipt
    } catch (error) {
      throw method === 'click' ? new ClickFailure(error) : new ActionFailure(error)
    }
  }

  click(params: ClickParams): Promise<Receipt> {
    return this.observedInput({ ...params, method: 'click' })
  }

  async typeText(params: TypeParams): Promise<Receipt> {
    return this.input<Receipt>('type_text', params)
  }

  async pressKey(params: KeyParams): Promise<Receipt> {
    return this.input<Receipt>('press_key', params)
  }

  async scroll(params: ScrollParams): Promise<Receipt> {
    return this.input<Receipt>('scroll', params)
  }

  async setValue(params: SetValueParams): Promise<Receipt> {
    return this.input<Receipt>('set_value', params)
  }

  async drag(params: DragParams): Promise<Receipt> {
    return this.input<Receipt>('drag', params)
  }

  async performSecondaryAction(params: SecondaryActionParams): Promise<Receipt> {
    return this.input<Receipt>('perform_secondary_action', params)
  }

  async paste(params: PasteParams): Promise<Receipt> {
    return this.input<Receipt>('paste', params)
  }

  // ---------------------------------------------------------------- audio

  /**
   * 开始录制系统音频（WASAPI loopback，24 kHz 双声道）。
   *
   * 采集输出设备的混音，同一时刻只允许一个录音任务。
   */
  async startAudioRecording(params: AudioParams = {}): Promise<{ recording: boolean; maxDurationMs: number }> {
    return this.request('start_audio_recording', params)
  }

  /** 停止录制并返回 WAV。没有进行中的录制时报 `-32602`。 */
  async stopAudioRecording(): Promise<Audio> {
    const audio = await this.request<Omit<Audio, 'dataUrl'>>('stop_audio_recording')
    return { ...audio, dataUrl: mediaUrl(audio) }
  }

  // ---------------------------------------------------------------- desktop

  /**
   * 按显示器截图，首次默认选择鼠标所在屏幕。
   */
  async captureDesktop(params: DesktopCaptureParams = {}): Promise<DesktopScreenshot> {
    return this.request<DesktopScreenshot>('capture_desktop', params)
  }

  annotate(annotations: Annotation[], source: AnnotationSource = {}) {
    return this.request<{ presented: true }>('annotate', { ...source, annotations }, 15_000)
  }

  clearAnnotations() {
    return this.request<{ cleared: true }>('clear_annotations')
  }

  startGuide() {
    return this.request<{ mode: 'guide' }>('guide_start')
  }

  guideStep(params: AnnotationSource & { annotations: Annotation[]; waitFor: GuideWait; timeoutMs?: number }) {
    // Includes the independent native user wait and cold overlay startup.
    return this.request<{ status: 'observed' | 'timeout' }>('guide_step', params, 140_000)
  }

  // ---------------------------------------------------------------- desktop input

  /**
   * 桌面级点击。
   *
   * 与窗口级 `click` 的区别：没有目标窗口。helper 要求至少截过一次图，
   * 且坐标落在截图覆盖的屏幕区域内。
   */
  async desktopClick(params: DesktopPointerParams): Promise<DesktopReceipt> {
    return this.input('desktop_click', params)
  }

  /** 把指针移到屏幕坐标。 */
  async desktopMove(params: DesktopPointerParams): Promise<DesktopReceipt> {
    return this.input('desktop_move', params)
  }

  /** 在屏幕坐标处滚轮，`deltaX` / `deltaY` 以 120 为一格，正 X 向右、正 Y 向下。 */
  async desktopScroll(
    params: DesktopPointerParams & { deltaX?: number; deltaY?: number },
  ): Promise<DesktopReceipt> {
    return this.input('desktop_scroll', params)
  }

  /** 按顺序拖过 `path` 里的点。少于两个点会被拒绝。 */
  async desktopDrag(params: DesktopDragParams): Promise<DesktopReceipt> {
    return this.input('desktop_drag', params)
  }

  /** 在屏幕坐标处按下鼠标键并保持。与 `desktopMouseUp` 配对。 */
  async desktopMouseDown(params: DesktopPointerParams): Promise<DesktopReceipt> {
    return this.input('desktop_mouse_down', params)
  }

  /** 抬起鼠标键。位置就是当前光标位置。 */
  async desktopMouseUp(params: { button?: MouseButton } = {}): Promise<DesktopReceipt> {
    return this.input('desktop_mouse_up', params)
  }

  /** 桌面级逐字输入。 */
  async desktopTypeText(params: { text: string }): Promise<DesktopReceipt> {
    return this.input('desktop_type_text', params)
  }

  /** 桌面级按键或 `+` 分隔的组合键。 */
  async desktopPressKey(params: { key: string }): Promise<DesktopReceipt> {
    return this.input('desktop_press_key', params)
  }

  /** 经剪贴板粘贴。用于一次粘贴多行或长文本，会替换系统剪贴板。 */
  async desktopPaste(params: { text: string }): Promise<DesktopReceipt> {
    return this.input('desktop_paste', params)
  }

  /** 取消进行中的桌面操作：释放由执行器按住的鼠标键。 */
  async desktopCancel(): Promise<{ ok: boolean }> {
    return this.input('desktop_cancel', {})
  }

  /** 清理桌面输入和截图，保留回合租约。Escape 中断由会话状态报告。 */
  async desktopClose(): Promise<{ ok: boolean; stopped: boolean }> {
    return this.input('desktop_close', {})
  }

  // ---------------------------------------------------------------- cursor

  /**
   * 抑制系统光标，让模型自己的指针成为屏幕上唯一的指针。
   *
   * 幂等。抑制由 helper 的专职子进程持有；helper 崩溃时子进程会自行复原，
   * 调用方不需要在异常路径上补偿。
   */
  async suppressSystemCursor(): Promise<{ suppressed: boolean; childPid?: number }> {
    return this.request('suppress_system_cursor')
  }

  /** 复原系统光标。没有抑制过时是空操作。 */
  async restoreSystemCursor(): Promise<{ suppressed: boolean }> {
    return this.request('restore_system_cursor')
  }

  // ---------------------------------------------------------------- overlay

  /**
   * 拉起覆盖层，按整个虚拟桌面铺满，并显示状态条。
   *
   * 覆盖层进程绘制指针与状态条，输入由 helper 独立派发。
   */
  async startOverlay(): Promise<{ overlay: boolean; pid: number; bounds: Bounds }> {
    return this.request('start_overlay')
  }

  /** 关闭覆盖层。 */
  async stopOverlay(): Promise<{ overlay: boolean }> {
    return this.request('stop_overlay')
  }

  /** 移动自绘光标。`pulse` 为真时画一次点击波纹。 */
  async overlayCursor(params: {
    x: number
    y: number
    pressed?: boolean
    pulse?: boolean
  }): Promise<{ overlay: boolean; x: number; y: number }> {
    return this.request('overlay_cursor', params)
  }

  /** 设置状态条文本。省略 `text` 隐藏状态条。 */
  async overlayPill(params: { text?: string } = {}): Promise<{ overlay: boolean; visible: boolean }> {
    return this.request('overlay_pill', params)
  }

  dispose(): Promise<void> {
    if (!this.closing) {
      this.generation++
      this.closing = this.transport.dispose()
    }
    return this.closing
  }
}
