/**
 * 协议类型。与 `crates/lunacua-helper` 的 JSON-RPC 结构一一对应。
 *
 * 约定：
 * - `windowId` 形如 `win32:0x00041a0c@1234`（句柄 + 进程 id）
 * - `observationId` 形如 `obs-3`
 * - `elementId` 形如 `obs-3-12`（观察序号 + 节点序号）
 *
 * 元素 ID 绑定到生成它的观察；服务端拒绝使用旧观察的元素。
 */

export type CursorStyle = 'hidden' | 'system' | 'highlight'

/** 物理像素矩形。屏幕坐标或窗口相对坐标，由字段所在位置决定。 */
export interface Bounds {
  x: number
  y: number
  width: number
  height: number
}

export interface WindowRef {
  /** `win32:0x00041a0c@1234` */
  windowId: string
  app: string
  title: string
  bounds: Bounds
}

export interface WindowSummary extends WindowRef {
  className?: string
  focused: boolean
  minimized: boolean
}

export interface AppSummary {
  id: string
  displayName: string
  executable?: string | null
  /**
   * 标识的来源。
   *
   * - `shell`：`shell:AppsFolder` 的 AUMID
   * - `package`：包仓库直读（`AppModel\Repository\Packages`）
   * - `app_path`：`App Paths` 注册表项
   * - `installed`：已安装程序的可执行文件
   * - `alias`：Windows 应用执行别名
   * - `running`：正在运行的进程
   */
  source?: 'shell' | 'package' | 'app_path' | 'installed' | 'alias' | 'running'
  /**
   * 累计启动次数，来自 `UserAssist`。0 表示没有记录。
   *
   * 用户关闭「显示最近使用的程序」时整个系统表都是空的，此时这个值恒为 0，
   * 目录按显示名排序。
   */
  useCount?: number
  /** 最后一次使用时间，Unix 秒。`null` 表示没有记录。 */
  lastUsedUnix?: number | null
}

export interface ElementMeta {
  role: string
  name?: string | null
  value?: string | null
  states: string[]
  actions: string[]
  bounds?: Bounds | null
}

export interface Screenshot {
  id: string
  zIndex: number
  mediaType: string
  bytes: number
  /** base64，不含 `data:` 前缀 */
  data: string
  /** `data:image/jpeg;base64,...`，可直接放进 `<img src>`。 */
  url?: string
  /**
   * 裁剪区域在屏幕上的原点（物理像素）。
   *
   * 缩放后 `width`/`height` 是编码尺寸，
   * `sourceWidth`/`sourceHeight` 是缩放前的物理尺寸，两者之比就是缩放比。
   */
  originX?: number
  originY?: number
  width?: number
  height?: number
  sourceWidth?: number
  sourceHeight?: number
}

/** 一段录制的系统音频。 */
export interface Audio {
  mediaType: 'audio/wav'
  bytes: number
  elapsedMs: number
  /** 录制期间未收到音频帧。端点发送的静音包计入录音时长。 */
  silent: boolean
  /** base64，不含 `data:` 前缀。 */
  data: string
  /** `data:audio/wav;base64,...`。 */
  dataUrl: string
  /** 落盘后的路径。当前实现不落盘，固定为 null。 */
  filepath: string | null
}

export interface Capabilities {
  protocolVersion: number
  desktopLease?: boolean
  inputInterruption?: boolean
  /** turn.start can reload the administrator policy for a different caller. */
  isolatedTurns?: boolean
  observedActions?: boolean
  foregroundHandoff?: boolean
  /** Declared only by older helpers that implement shell_show. */
  desktopView?: boolean
  desktopScreenshotPixels?: boolean
  displaySelection?: boolean
  guide?: boolean
  epoch: number
  platform: string
  screenshot: boolean
  accessibility: boolean
  input: string
  captureWidth: number
  treeBudget: number
  maxDepth: number
  childLimit: number
  /** 音频录制是否启用（`LUNA_ENABLE_AUDIO=1`）。默认 false。 */
  audio?: boolean
  /** 系统光标抑制是否可用。Windows 上为 true。 */
  systemCursor?: boolean
  /** 自绘覆盖层是否可用。覆盖层是独立进程。 */
  overlay?: boolean
}

export interface Observation {
  observationId: string
  epoch: number
  window: WindowRef
  /** 格式化文本树，每行一个元素，元素带 id */
  tree: string
  /** elementId → 元数据 */
  elements: Record<string, ElementMeta>
  truncated: boolean
  elapsedMs: number
  focusedElement?: { role: string; name: string } | null
  /** 当前树中可核实的键盘目标。canType 同时要求可写文本和可核实的选区。 */
  keyboard?: { element: string; canType: boolean } | null
  selectedText?: string | null
  /** 选区覆盖的元素。多选控件只有这里有信息，`selectedText` 会漏。 */
  selectedElements?: Array<{ role: string; name: string }>
  documentText?: string | null
  /**
   * 浏览器窗口当前显示的 URL。
   *
   * 从 `document`（`RootWebArea`）的 `Value` 读，退回地址栏的 `Value`。非浏览器
   * 窗口为 `null`。URL 策略按它判定，所以它同时是「模型看到的是哪一页」的
   * 权威来源。
   */
  url?: string | null
  screenshots?: Screenshot[]
  /** 截图失败时的降级原因。树仍然可用。 */
  degraded?: string
}

export type Dispatched = 'sent' | 'possibly_sent' | 'not_sent'
export type Route = 'uia_pattern' | 'send_input' | 'clipboard'

export interface Receipt {
  dispatched: Dispatched
  route: Route
  elapsedMs: number
  warning?: string
  /** 输入进行期间检测到前台被切走；本回合停止写入。 */
  foregroundChanged?: boolean
  /** Exact executable and foreground change verified after an observed launch click. */
  handoffWindowId?: string
  availableWindowId?: string
}

export interface Stability {
  stable: boolean
  elapsedMs: number
  samples: number
}

/** 派发事件。在 helper 调用 OS 输入 API 的那一刻产生。 */
export interface DispatchEvent {
  observationId: string
  kind: 'click' | 'type' | 'key' | 'scroll' | 'drag' | 'setValue' | 'secondaryAction'
  route: Route
  windowId: string
  /** 屏幕坐标（物理像素）。键盘类动作为 null。 */
  point: { x: number; y: number } | null
}

export type StatePhase = 'observing' | 'acting' | 'idle' | 'interrupted' | 'expired' | 'user_takeover'

// ---------------------------------------------------------------- policy

export type Access = 'allow' | 'approve' | 'deny'

/** 一条浏览器 URL 规则。 */
export interface UrlRule {
  action: 'allow' | 'deny'
  /** 主机名，支持 `*.example.com`。 */
  host?: string
  port?: number
  /** 路径前缀。 */
  path?: string
  /** 协议。省略表示 http 与 https 都匹配。 */
  scheme?: string
  note?: string
}

export interface UrlPolicy {
  /** 没有规则匹配时的判定。默认 `allow`。 */
  default?: 'allow' | 'deny'
  rules?: UrlRule[]
}

/**
 * 应用与浏览器访问策略。helper 从本地文件加载配置，宿主可通过 policy.set 更新会话策略。
 */
export interface Policy {
  /** 整体开关。false 时所有动作被拒绝（`Computer Use is disabled by policy`）。 */
  enabled?: boolean
  /** 未在 `aumids` 里列出的应用。默认 `approve`。 */
  defaultAppAccess?: Access
  aumids?: { allow?: string[]; deny?: string[] }
  /** false 时浏览器一律不允许操作。 */
  allowBrowserAndComputerUse?: boolean
  /** false 时「一直允许」降级为单次审批。 */
  allowPersistentApproval?: boolean
  browserUrlPolicy?: UrlPolicy
}

/** 一次审批请求。 */
export interface ApprovalRequest {
  /** 回填给 `policy.approve` 的标识：AUMID → 完整路径 → 进程名。 */
  app: string
  displayName: string
  /** `high` 表示密码管理器或安全软件。 */
  riskLevel: 'low' | 'high'
  /** 策略是否允许「一直允许」。 */
  allowPersistentApproval: boolean
  /** 分类：`terminal` / `password_manager` / `security_software` / `browser`。 */
  kinds: string[]
}

export interface PolicyState {
  policy: Policy
  /** 应用标识 → `persistent` / `once`。 */
  approvals: Record<string, 'persistent' | 'once'>
  turn: { id: string | null; active: boolean }
}

/** `launch_app` 的回执：启动前校验到的身份。 */
export interface LaunchReceipt {
  ok: true
  app: string
  displayName: string
  executable?: string | null
  /** 版本资源里的 `ProductName`。 */
  productName: string
  version?: string | null
  /** 签名主体。`null` 表示未签名（打包应用常见）。 */
  signer: string | null
}

export interface ObserveParams {
  windowId: string
  includeTree?: boolean
  includeScreenshot?: boolean
  cursorStyle?: CursorStyle
  includeDocumentText?: boolean
  /** 只保留名称或角色匹配该关键词的子树 */
  query?: string
  /** 截图的最大宽度，0 表示保持原尺寸 */
  maxWidth?: number
}

export interface ClickParams {
  observationId: string
  elementId?: string
  point?: { x: number; y: number }
  button?: MouseButton
  clickCount?: number
  /** Exact installed app display name whose foreground is expected after this click. */
  expectApp?: string
  /**
   * 坐标点击必须提供产生该像素坐标的截图 ID；元素点击省略。
   */
  screenshotId?: string
}

export interface TypeParams {
  observationId: string
  text: string
  /** 指定输入框时先点它，再输入 */
  elementId?: string
}

export interface KeyParams {
  observationId: string
  /** `Control+a`、`Return`、`F5` */
  key: string
}

export interface ScrollParams {
  observationId: string
  /**
   * 任意量滚动：百分比位移，负值表示左/上，正值表示右/下，范围 ±100。
   * 与 `direction` 二选一；给了 `scrollX`/`scrollY` 时按它执行。
   */
  scrollX?: number
  scrollY?: number
  /** 按页滚动。只在没有 `scrollX`/`scrollY` 时生效。 */
  direction?: 'up' | 'down' | 'left' | 'right'
  amount?: number
  /** 有元素时优先用 ScrollPattern，没有则退回滚轮 */
  elementId?: string
  screenshotId?: string
}

export interface SetValueParams {
  observationId: string
  elementId: string
  value: string
}

export interface DragParams {
  observationId: string
  from: { x: number; y: number }
  to: { x: number; y: number }
  button?: MouseButton
  screenshotId?: string
}

export interface SecondaryActionParams {
  observationId: string
  elementId: string
  action: string
}

export interface PasteParams {
  observationId: string
  text: string
}

export interface AudioParams {
  /** 默认 60000，上限 300000。 */
  maxDurationMs?: number
}

export type Annotation = { label?: string; step?: number } & (
  | ({ type: 'rect'; width: number; height: number } & Point)
  | ({ type: 'circle'; radius: number } & Point)
  | { type: 'arrow'; from: Point; to: Point }
  | ({ type: 'label'; label: string } & Point)
)

export type GuideWait = 'click' | 'scroll' | 'input' | 'drag' | 'confirm'
export interface GuideRequest extends DisplayOptions {
  target?: Point & { width?: number; height?: number }
  text?: string
  step?: number
  waitFor?: GuideWait
  annotations?: Annotation[]
  timeoutMs?: number
}

export interface AnnotationSource {
  observationId?: string
  screenshotId?: string
}

export interface DisplayOptions {
  /** One-based display number. Omit to keep the current display. */
  display?: number | 'all'
  /** Numbered thumbnails of other displays, included on the first capture by default. */
  overview?: boolean
}

export interface DesktopScreenshot extends Screenshot {
  dragReleased?: boolean
  display?: number | 'all'
  displayCount?: number
  overview?: Pick<Screenshot, 'mediaType' | 'bytes' | 'data'>
}

export interface DesktopCaptureParams extends DisplayOptions {
  /** 等待当前显示范围相对上一张主图有明显变化。超时仍返回最新图。单位毫秒。 */
  waitForChange?: number
  cursorStyle?: CursorStyle
  /** 截图的最大宽度，0 表示保持原尺寸。 */
  maxWidth?: number
}

export interface WaitParams {
  windowId: string
  timeoutMs?: number
  stableSamples?: number
}

/** JSON-RPC 错误码。 */
export const ErrorCode = {
  Parse: -32700,
  InvalidRequest: -32600,
  MethodNotFound: -32601,
  InvalidParams: -32602,
  Internal: -32603,
  Interrupted: -32000,
  ObservationStale: -32001,
  ElementStale: -32002,
  EpochMismatch: -32003,
  WindowNotFound: -32004,
  WindowMinimized: -32005,
  UserInputDetected: -32006,
  IntegrityBlocked: -32007,
  SessionEnded: -32008,
  OutcomeUnknown: -32009,
  DesktopLocked: -32010,
  PolicyDenied: -32011,
  ApprovalRequired: -32012,
} as const

export type ErrorCode = (typeof ErrorCode)[keyof typeof ErrorCode]

/** 鼠标按键支持全名和单字母别名。 */
export type MouseButton = 'left' | 'right' | 'middle' | 'l' | 'r' | 'm'

/** 截图内的像素坐标。 */
export interface Point {
  x: number
  y: number
}

/** 以虚拟桌面物理坐标指定目标。 */
export interface DesktopPointParams {
  x?: never
  y?: never
  point: Point
  /** 来自 `captureDesktop` 的 `id`，省略时使用最近一张桌面截图。 */
  screenshotId?: string
  button?: MouseButton
  clickCount?: number
}

/** 平铺 x/y 以最新桌面截图的左上角为原点，单位为图像像素。 */
export type DesktopPointerParams = DesktopPointParams | (
  Point & Pick<DesktopPointParams, 'button' | 'clickCount'> & { point?: never; screenshotId?: never }
)

/** 物理桌面坐标路径，至少两个点。 */
export interface DesktopDragParams {
  path: Point[]
  screenshotId?: string
  button?: MouseButton
}

/** 桌面级动作的回执。没有 `elapsedMs` 与 `warning`——它们只属于窗口级动作。 */
export interface DesktopReceipt {
  dispatched: 'sent' | 'possibly_sent' | 'not_sent'
  route: 'send_input' | 'clipboard'
  point?: Point
  from?: Point
  to?: Point
  points?: Point[]
  /** `desktop_mouse_down` / `desktop_mouse_up` 回执里被按下或抬起的键。 */
  held?: MouseButton
  released?: MouseButton
}

/**
 * 分步拖动：start 按住鼠标，move_to 移动指针，end 释放按键。
 * 两次移动之间可以截图。
 */
export interface DragHandle {
  start(point: Point): Promise<DesktopReceipt>
  move_to(point: Point): Promise<DesktopReceipt>
  end(): Promise<DesktopReceipt>
}
