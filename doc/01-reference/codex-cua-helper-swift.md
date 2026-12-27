# Swift helper（`codex-computer-use-swift.exe`）与 Windows 3 / Appshot

分析样本：`@oai/sky@0.8.8/bin/windows/swift/x64/codex-computer-use-swift.exe`（`56,674,608` 字节，SHA-256 `425f45a12fea3b38c0da5607bcea669e7d34688df882e97e70d58ed611618ab3`）。同目录携带 `MSVCP140.dll`、`VCRUNTIME140.dll`、`VCRUNTIME140_1.dll`。0.8.8 的 `.text`、`.rdata`、`.data`、`.pdata`、`.rsrc` 与各 `.sw5*` 段和 0.8.6 逐字节一致，差异仅在 Authenticode 签名/证书表（CA 03→CA 04）与 PE 校验和/时间戳。

Swift 二进制没有 PDB，但保留了大量 Swift 反射类型名、CodingKeys 字段名、错误文案和源文件名；本文以这些结构证据还原其协议与行为。该 helper 当前未被 Codex App 默认路径启用（宿主未设置 `OAI_SKY_WINDOWS_API=windows_3`，统一 `cua_repl` 也不支持 `windows_3`）。

## 一、构建与二进制结构

- PE x86-64，`.text` `0xf86ff6` 字节，`.rdata` `0x249509c` 字节；
- 含 Swift 专用段：`.sw5acfn`、`.sw5asty`、`.sw5bltn`、`.sw5cptr`、`.sw5entr`、`.sw5flmd`、`.sw5hash`、`.sw5mpen`、`.sw5prt`、`.sw5prtc` 等；
- 工具链路径：`swift-6.3-windows-toolchain`；Swift 运行时/标准库/Foundation/Dispatch/Markdown/ICU 全部打包在内；
- 自有 Swift 源码文件（仅部分文件路径被运行时断言保留）：

```text
ComputerUseWindows/CompositionOverlay.swift
ComputerUseWindows/User32OverlayWindow.swift
ComputerUseWindows/WindowsAppshotCoordinator.swift
ComputerUseWindows/WindowsAppshotTransitionDriver.swift
ComputerUseWindows/WindowsComputerUseOverlay.swift
ComputerUseWindows/WindowsCursorTransition.swift
ComputerUseWindows/WindowsWindowCursor.swift
Animation/AnimationCoordinator.swift
Animation/AnimationFrameSource.swift
Animation/WindowsAnimationActor.swift
UIComposition/CompositionCommitClock.swift
UIComposition/WindowsUICompositionABI.swift
```

- 依赖系统 DLL：`USER32/GDI32/DWrite/D3D11/D2D1/dwmapi/ole32/oleaut32/shell32/shlwapi/advapi32/version/winhttp/winmm/ws2_32/IPHLPAPI/BCrypt/...`；
- 关键导入：`SendInput`、`SetWindowsHookExW`、`OpenInputDesktop`、`SetWindowDisplayAffinity`、`CreateWindowExW`、`CoCreateInstance`、`DwmFlush`、`RegOpenKeyExW` 等；WinRT 接口通过 COM 动态激活（`Windows.Graphics.Capture`、`Windows.UI.Composition` 等）。

## 二、CLI、标准输入输出与协议

### 1. CLI

```text
Usage: codex-computer-use [--parent-pid <pid>]
Runs the Windows Codex Computer Use service over standard input and output.
```

另有隐藏子命令/参数：

```text
--system-cursor-manager
--previous-notify / turn-ended（与 Rust helper 相同的 notify 更新逻辑）
```

错误：`unknown argument: <arg>`、`--parent-pid requires a process ID`、`invalid parent process ID: ...`、`unexpected extra argument: ...`。

### 2. 标准输入输出限制

```text
computer use stdin line exceeded 1 MiB
computer use stdin queue exceeded 64 requests
computer use request queue exceeded 64 requests
computer use stdout queue exceeded 16 MiB
computer use stdout is closed
computer use stdin thread failed with Win32 error ...
computer use stdout thread failed with Win32 error ...
computer use stdin did not stop within ...
computer use stdout did not drain within ...
```

每行一个 JSON 请求；stdin 读取线程与请求队列解耦；stdout 输出队列上限 16 MiB。

### 3. 请求信封

Swift 反射字段：

```text
CodingKeys: id, method, params, meta, window_protocol_version
```

请求：

```json
{
  "window_protocol_version": 1,
  "id": 1,
  "method": "get_window_state",
  "params": { ... },
  "meta": { ... }
}
```

响应：

```json
{"id": 1, "ok": true, "result": {...}}
{"id": 1, "ok": false, "error": "..."}
{"id": 1, "ok": false, "approvalRequest": {...}}
```

错误前缀：

- `invalid request: ...`
- `unsupported method: <name>`
- `unsupported Window3 method: <name>`
- `Window3 params must be an object`
- `Window3 protocol version <n> is not supported by this backend`
- `Window3 is not supported by this backend`
- `Full desktop is not enabled by this backend` / `Full desktop is not enabled`
- `Full desktop is closed`

### 4. 方法枚举

协议方法分三组：

#### 服务与音频

```text
service_info
diagnostic_state
close
end_turn
start_audio_recording
stop_audio_recording
get_capture_border_access
request_capture_border_access
```

#### Windows 3（默认 backend）

```text
list_apps
list_windows
get_window
get_window_state
launch_app
activate_window
perform_secondary_action
set_value
select_text
click_element
scroll_element
click
drag
scroll
type_text
paste
press_key
move
```

#### 全桌面（`SKY_WINDOWS_FULL_DESKTOP=1`）

```text
desktop_get_screenshot
desktop_prepare_input
desktop_click
desktop_move
desktop_mouse_down
desktop_mouse_up
desktop_scroll
desktop_type_text
desktop_press_key
desktop_paste
desktop_cleanup_mouse_up
```

JS 全桌面客户端还会发送 `desktop_close`、`desktop_cancel`，但当前二进制里未找到这两个方法的可读字面量；它们在 Swift 层的分派仍未定位。

#### Windows Appshot（宿主/捕获子系统）

```text
get_appshot_target
capture_appshot
prepare_appshot_capture
begin_appshot_capture
begin_prepared_appshot_capture
cancel_prepared_appshot_capture
load_appshot_capture_source
complete_appshot_capture
finish_appshot_capture
set_appshot_hotkey
handle_appshot_hotkey_event
```

`Appshot` 是截屏覆盖/窗口选择动画子系统，不属于 `cua_repl` 模型 API。相关类型：`WindowsAppshotCoordinator`、`WindowsAppshotTransitionDriver`、`WindowsAppshotHotkeyController`、`WindowsAppshotCapturePipeline`、`WindowsAppshotPresentationSession`、`WindowsAppshotAccessibilityCapture` 等。

### 5. `service_info` 与能力

`ComputerUseServiceInfo` 返回协议版本/backend/capabilities/serviceInfo 字段；能力字段可见：

```text
experimentalBackgroundInput
inputMonitorAvailable
appshotAccessibilityFailure
appshotPresentationFailure
inputMonitorFailure
```

另有能力标识：

```text
windows_capture_border_access_v1
computer_audio_v1
full_desktop_pointer_v1
full_desktop_timing_v1
full_desktop_timing_v2
```

全桌面 `desktop_get_screenshot` 的等待条件、帧时间戳筛选及上述时序能力的核对记录见 [Windows 全桌面截图时序](codex-cua-desktop-timing.md)。

## 三、Windows 3 参数与类型

### 1. 参数 CodingKeys（全集）

```text
max_duration_ms window include_text include_screenshot native_resolution disable_diff
x y element_index screenshot_id action value text prefix suffix selection_type selection
screenshotId click_count mouse_button delivery_mode direction pages
from_x from_y to_x to_y scrollX scrollY mime_type key
```

Swift 解码使用 camelCase 与部分 snake_case 别名（例如 `screenshot_id`/`screenshotId`、`from_x` 等）。

### 2. 返回字段（结构字典）

```text
Window: app, displayName, id, title, frame, owner
WindowState: window, screenshots, accessibility
Screenshot: id, zIndex, url, originX, originY, width, height, nativeWidth, nativeHeight
AccessibilityState: tree
CacheDiagnostics: zIndex, url, originX, originY, width, height, appId, processId,
                 rootHwnd, inputHwnd, processName, bounds,
                 snapshotRevision, accessibilityRevision, accessibilitySnapshotCount,
                 captureCachedSessionCount, lastCaptureInvalidationReason
```

- `Window.id` 在协议里可能是 string/number 编码转换：Swift 文案 `window.id must be a native window handle encoded as a decimal string`、`window.app is required and must be a nonempty string`、`window app mismatch: expected ...`；
- `Window` 新增 `displayName`、`frame`、`owner`（用于拥有者对话框/弹出窗口）；
- 截图新增 `nativeWidth`/`nativeHeight`，对应 `native_resolution` 选项；
- `get_window_state` 支持 `disable_diff` 重置 diff 基线并重新分页；文本分页错误/提示：`call get_window_state with include_text=true and include_screenshot=false to retrieve the next page`。

### 3. Window3 与 Window2 的行为差异

| 能力 | Window3 实现 |
| --- | --- |
| 窗口身份 | 不透明 ID + owner；`get_window` 按 id 查询并可校验 app |
| 状态 | 带缓存分页/差异的可访问性文本；默认 paged/diff |
| 点击 | `click` / `click_element` / `click`（元素或截图坐标），无 window2 的 `duration` 强约束；`click_count` 1–3，右键双击拒绝 |
| 移动 | `move`：把虚拟光标移到元素/坐标 |
| 滚动 | `scroll_element {element_index, direction, pages}` 或坐标 `scroll` |
| 粘贴 | `paste {text, format: text|md|html}`，支持原生 Office/Word/Excel/PowerPoint 与 HTML paste |
| 选择文本 | `select_text {element_index, text, prefix?, suffix?, selection_type}` |
| 文本输入 | `type_text` 会激活窗口并输入到焦点控件；`HTML paste to an inactive Chromium page is not supported without activating its window.` |
| 次级动作 | `perform_secondary_action`；`Window3 requires activate_window to bring a window to the foreground` |
| 音频 | `start/stop_audio_recording`（与 Rust 相同 `max_duration_ms` 约束，WAV 24kHz stereo） |

`Window3` 相关错误：

```text
window state changed; call get_window_state before retrying
browser-owned native dialog changed; call get_window_state before retrying
accessibility element changed; call get_window_state before retrying
call get_window_state with include_text before using an accessibility element
window changed; call get_window_state before using an accessibility element
call get_window_state before issuing coordinate input
window bounds changed; call get_window_state before issuing coordinate input
window bounds changed; take a fresh window state before retrying
window changed; take a fresh window state before retrying
window changed; discover the window again
window is unavailable; discover the window again
has no clickable bounds
```

### 4. 坐标、截图目标与安全校验

Swift 结构：`WindowsScreenshotSpace`、`WindowsScreenshotTarget`、`WindowCaptureGeometry`、`WindowsInputPoint`、`WindowsInputAuthorization`、`WindowsInputAuthorizationError`、`WindowsDesktopController`。

- `element_index` 与 `x/y` 互斥；`move` 同样要求二选一；
- 坐标必须绑定最新窗口状态/指定截图区域，旧 bounds 拒绝；
- `WindowFromPoint` / owner / 前景进程校验；
- 锁屏/安全桌面防护：`cannot confirm that the Windows desktop is unlocked because it has no foreground window`、`foreground process is Consent.exe / Winlogon.exe / LogonUI.exe / LockApp.exe`、`cannot inspect the foreground process executable name`；
- 浏览器拥有的原生对话框有独立身份与前景保护：`browser-owned native dialog identity changed before input`、`browser-owned native dialog foreground identity changed`、`browser-owned native dialog foreground restoration failed`、`browser-owned native dialog has ambiguous close controls`、`browser-owned native dialog button did not close its dialog`。

## 四、输入投递：foreground / experimental background

类型：`ComputerUseInputDeliveryMode`（`foreground` / `background`）、`WindowsInputAuthorization`、`InputOwner`、`InputSlot`、`DesktopInputLease`、`WindowsWindowInputArbiter`、`WindowsInputInterruption`、`WindowsInputSecurityInterruption`。

- 默认 `foreground`：激活目标窗口后注入；激活/前景恢复失败有完整恢复指令（`window operation failed: ...; foreground completion also failed: ...`）；
- `experimentalBackgroundInput`：支持后台输入路径；`delivery_mode` 仅在能力开启时可用；错误：
  - `unsupported input delivery mode`
  - `Another Computer Use input mode is active; close it or end the turn before switching modes`
  - `background input target process changed before injection`
  - `background input target moved to another window before injection`
  - `background pointer target is not owned by the selected application`
  - `background keyboard target is not owned by the selected application`
  - `background input foreground changed after restoration` / `did not restore` / `restoration was rejected`
  - `background input owner identity changed before restoration` / `window identity changed ...` / `window group changed ...`
  - `background Explorer navigation changed the foreground window`
  - `background keyboard completion failed: ...`
  - `background keyboard target changed before input` 等
- 会话内互斥：`Another Computer Use session stopped while controlling this window`（共享输入状态锁）；
- 用户输入中断：`WindowsInputInterruption` / `WindowsInputSecurityInterruption`；`UserInterruptionMonitor` 与低级钩子；物理 Escape 停止与 Rust 相同。

## 五、粘贴状态机（Office 原生粘贴 + 恢复剪贴板）

Swift helper 原生粘贴比 Rust 复杂，类型：

```text
ComputerUsePasteParams
PasteKeyAcknowledgements
WindowsClipboard
WindowsPasteAutomationTarget
WindowsPasteFailure
WindowsExcelPasteFocusReadError
WindowsExcelPasteRoutingError
WindowsWord... / PowerPoint 相关文案
```

规则与错误：

- 支持 `format: text | md | html`；`paste format must be text, md, or html`；
- 剪贴板备份/恢复：`clipboard changed while pasting`、`clipboard changed while pasting; the user's clipboard was preserved`、`clipboard is unavailable or another session did not restore it`、`clipboard text is invalid or exceeds four MiB`、`unsupported clipboard MIME type: ...`、`clipboard contains a format that cannot be safely preserved`；
- 原生 Office 粘贴路径：
  - Excel：目标活动文档/选区校验；`Excel Paste returned successfully, but post-paste validation failed...` → `WINDOWS_PASTE_VERIFICATION_FAILED`；
  - 已调用但结果未知 → `WINDOWS_PASTE_OUTCOME_UNKNOWN`（`Do not automatically repeat paste or fall back to type_text`）；
  - 未开始 → `WINDOWS_PASTE_NOT_STARTED`（可先解决阻塞，普通文本框可退回 `type_text`）；
  - Word/PowerPoint 选区变化 → `take a fresh window state`；文档/活动选区错误分别提示；
- 浏览器 HTML 粘贴：`HTML paste to an inactive Chromium page is not supported without activating its window.`；
- 错误文案已经是给模型的动作指令，明确禁止在 `OUTCOME_UNKNOWN` 下盲目重放。

## 六、UIA / 可访问性树 / 缓存诊断

类型：

```text
UIAutomationContext
UIAutomationSnapshot
UIAutomationSnapshotLease
UIAutomationSnapshotPayload
UIAutomationSnapshotQuery
UIAutomationCapturedElement
UIAutomationElement
UIAutomationElementFingerprint
UIAutomationFocusedControl
UIAutomationTextEnrichment
UIAutomationTextMatch
UIAutomationTextRange
UIAutomationTextSelection
UIAutomationBrowserDialog
UIAutomationBrowserDialogProvenance
UIAutomationCapturePurpose / Scope
AccessibilityTree
AccessibilityTreeBuilder
AccessibilityTreePresentation
AccessibilityTreeTextDifference
AccessibilityNode
AccessibilityRole / RoleKind
AccessibilityValueType
AccessibilityTransformationItem
AccessibilityDifferenceLineBudgetExceeded
```

- 使用 UIA `UIAutomation` 原生接口，结合 `AccessibilityTreeBuilder` 做树压缩/差异；`AccessibilityTreeTextDifference` 生成 paged diff；
- `WindowsWindowStateCache`、`WindowsWindowStateController`、`WindowsAccessibilityTreeRevision`、`WindowsAccessibilityIdentity` 维护按窗口的身份/版本；
- `WindowsAccessibilityIdentity` 用 fingerprint/进程/元素身份校验，旧元素报 `accessibility element changed; call get_window_state before retrying`；
- 对浏览器-owned 原生对话框单独跟踪 provenance（`UIAutomationBrowserDialogProvenance`）并与前台 guard 联动；
- `DiagnosticState` 暴露 `cacheDiagnostics` 各字段，与 Rust 对应。

工具表面 API（window3）对应的 Swift 类型：`ComputerUseListAppsParams`、`ComputerUseGetWindowParams`、`ComputerUseGetWindowStateParams`、`ComputerUseClickParams`、`ComputerUseElementClickParams`、`ComputerUseDragParams`、`ComputerUseScrollParams`、`ComputerUseElementScrollParams`、`ComputerUseMoveParams`、`ComputerUseTypeTextParams`、`ComputerUsePasteParams`、`ComputerUsePressKeyParams`、`ComputerUseSelectTextParams`、`ComputerUseSetValueParams`、`ComputerUsePerformSecondaryActionParams`、`ComputerUseLaunchAppParams`、`ComputerUseActivateWindowParams`。

## 七、窗口发现、应用目录与安全策略

类型：

```text
WindowsAppCatalog / WindowsAppCatalogProjection
WindowsApplications / WindowsApps / WindowsApplicationRecord
WindowsDiscoveredWindow / WindowsDiscoveryBroker
WindowsDiscoveryExclusionPolicy
WindowsWindowIdentity / WindowsValidatedWindowRecovery
WindowsProductPolicy
ComputerUseAllowForbiddenTargets
ComputerUseAppApprovalRequest / ComputerUseAppApprovalRiskLevel
ComputerUseApprovalRequired
WindowsAppApproval
```

行为与字符串：

- 应用发现返回 `displayName`、`identifier`、`targetPath`、`processKeys`、`windows` 等；
- `launch_app` 前解析应用身份、可执行状态与产品策略：`product policy blocks this app: ...`、`policy requires a registered packaged app`、`app catalog identity changed before launch`、`policy requires an executable path` 等；
- 策略字段：`allowBrowserAndComputerUse` / `allow_browser_and_computer_use`、`featureRequirements/features`、`computerUse/computer_use`、`allow_persistent_approval`、`defaultAppAccess/default_app_access`、`aumids/{allow,deny}/exes`；
- 审批返回 `approvalRequest { app, displayName, riskLevel: low|high, allowPersistentApproval }`；错误 `Computer Use requires approval to use <displayName>`、`Computer Use was not approved to use <displayName>`；
- 用户输入/安全中断可返回 `WindowsInputSecurityInterruption`，停止当前 turn；
- 浏览器 URL 策略类型 `BrowserURLPolicy`、`BrowserURLPolicyTurnDenials`、`UIAutomationBrowserDialog`：对浏览器原生对话框与导航 URL 做 turn 级拒绝记录。

## 八、音频（`computer_audio_v1`）

类型：`ComputerUseAudio`、`WindowsAudioRecorder`、`ComputerUseStartAudioRecordingParams`。

- 文案与 Rust helper 相同：默认输出设备、loopback 捕获、24kHz stereo WAV、`max_duration_ms` 100–300000；
- 状态错误：`computer audio recording is not enabled`、`computer audio recording is not active`、`computer audio recording belongs to another session`、`computer audio recording is already active`、`computer audio recording did not start in time`、`computer audio recording did not stop in time`；
- `computer audio packet has no data` / `size changed while reading` / `release computer audio packet`；
- `service_info` capability `computer_audio_v1`；
- 需要单次会话人工审批（无持久批准）。

## 九、覆盖层、光标与 Appshot 呈现

类型与文件：

```text
WindowsComputerUseOverlay
WindowsWindowCursor / WindowsCursorPresenter / WindowsCursorTransition
WindowsCursorRenderer / WindowsCursorAppIdentity / WindowsCursorInteractionGate
CompositionOverlay / User32OverlayWindow
WindowsUICompositionABI / WindowsUICompositionABI
WindowsAppshotPresentationSession / WindowsAppshotPreparedContent
WindowsAppshotTransitionDriver / WindowsAppshotCapturePipeline
WindowsAppshotHotkeyController / WindowsAppshotOperation
```

- 光标覆盖层使用 `Windows.UI.Composition` + D3D11/D2D，支持光标过渡、按压/移动动画、App 身份过滤、交互门控；
- `--system-cursor-manager` 类似 Rust helper，管理真实系统光标抑制/恢复；
- Appshot 支持窗口捕获目标、热键事件、转场动画、准备/开始/取消/完成/加载来源；
- `get_capture_border_access` / `request_capture_border_access` 与捕获边框权限相关（`windows_capture_border_access_v1`）；
- 错误：`Appshot source frame must have positive finite dimensions`、`Appshot destination frame must have positive finite dimensions`、`Codex Appshot process cache` 等；
- 覆盖层/Appshot 当前主要是宿主 UI 功能，不是 `cua_repl` 的桌面操作 API。

## 十、类型清单（源码级结构）

从 Swift 反射元数据提取的主要自有类型：

```text
ComputerUseProtocol:
  ComputerUseRequest / ComputerUseResponse / ComputerUseMethod / ComputerUseServer
  ComputerUseServiceInfo / ComputerUseEmptyParams / ComputerUseConfiguration

Window / Windows:
  ComputerUseApp / ComputerUseWindow / ComputerUseWindowChangeEvent
  ComputerUseClickParams / Click / MouseButton / MouseButtonParam
  ComputerUseDragParams / ComputerUseScrollParams / ComputerUseMoveParams
  ComputerUsePressKeyParams / ComputerUseTypeTextParams / ComputerUsePasteParams
  ComputerUseSelectTextParams / ComputerUseTextSelection
  ComputerUseSetValueParams / ComputerUsePerformSecondaryActionParams
  ComputerUseLaunchAppParams / ComputerUseActivateWindowParams
  ComputerUseGetWindowStateParams / ComputerUseStartAudioRecordingParams

Windows Desktop / Capture:
  WindowsDesktopController / WindowsDesktopCapture / WindowsDesktopInputLease
  WindowsCapture / WindowsCaptureContext / WindowsCaptureRegion / WindowsCapturePhase
  WindowsCapturedFrame / WindowsCaptureEncoderContext / WindowsCaptureImageFormat
  WindowsMonitorCaptureTarget / WindowsGraphicsCaptureItem / FramePool / Session / Device
  WindowsScreenshotSpace / WindowsScreenshotTarget / WindowCaptureGeometry

Input / Security:
  WindowsInputAuthorization / WindowsInputAuthorizationError / WindowsInputFailure
  WindowsInputInterruption / WindowsInputSecurityInterruption
  WindowsWindowInputArbiter / WindowsInputPoint / WindowsInputDeliveryMode
  WindowsInputMonitor / DesktopInputTracker / InputSafetyLatch
  WindowsAppApproval / WindowsProductPolicy / WindowsAppCatalog

UI / Cursor / Appshot:
  WindowsComputerUseOverlay / WindowsWindowCursor / WindowsCursorPresenter
  WindowsCursorRenderer / WindowsCursorTransition / WindowsCursorPose
  WindowsCursorAppIdentity / WindowsCursorInteractionGate
  WindowsAppshotCoordinator / WindowsAppshotCapturePipeline / WindowsAppshotTransitionDriver
  WindowsAppshotHotkeyController / WindowsAppshotPresentationSession
```

这些类型与字段清单可以按“结构体名 + CodingKeys + 错误分支”还原出协议实现；Swift 方法体仍是编译后的机器码，没有原始源码文本。

## 十一、当前状态与接入结论

1. `@oai/sky@0.8.8` 包含完整的 `windows_3` 与全桌面 Swift 实现，同时服务宿主 Appshot 捕获桥；
2. 统一 `cua_repl` 当前只接受 `windows`（window2），`tinyskyAlt` 直接拒绝 `windows_3`；
3. `create_swift_transport` 在 `SKY_CUA_NATIVE_PIPE=1` 的托管 node_repl 环境中拒绝连接，因此 Swift 后端的完整能力（原生 Office 粘贴、`select_text`、`move`、分页 diff、后台输入、Appshot）未进入当前默认模型工具链；
4. 若未来切换 `OAI_SKY_WINDOWS_API=windows_3`，需要同时放开 `tinyskyAlt` 的版本分支、native pipe 传输与宿主审批/权限探测逻辑。

## 十二、原工程目录级可读源码重建

已按二进制保留的 12 个原始 `.swift` 路径与协议/行为分组重建 26 个 Swift 源文件（约 3300 行），输出到 `tmp/codex-cu/reconstructed-src/swift-helper/`：

- `README.md`：还原方式、证据等级、目录结构、已还原行为与未决点；
- `EVIDENCE.md`：关键文案与保留源文件路径的偏移/RVA 索引；
- `Package.swift` + `Sources/ComputerUse/`：
  - 原始保留路径：`ComputerUseWindows/{CompositionOverlay,User32OverlayWindow,WindowsAppshotCoordinator,WindowsAppshotTransitionDriver,WindowsComputerUseOverlay,WindowsCursorTransition,WindowsWindowCursor}.swift`、`Animation/{AnimationCoordinator,AnimationFrameSource,WindowsAnimationActor}.swift`、`UIComposition/{CompositionCommitClock,WindowsUICompositionABI}.swift`；
  - 重建分组：`Protocol/Protocol.swift`、`Backend/{CLI,StdioTransport,WindowsBackend,WindowsWindow3Backend,WindowsDesktopController,WindowsInput,WindowsAccessibility,WindowsCapture,WindowsAudio,WindowsSecurity,WindowsAppshot,WindowsPlatformSupport}.swift`。

文件头标注 `[证据]` 与 `[推断]`；这是原工程目录结构的可读等价源码，未作为可编译 Swift 工程验证，Swift 6.3 静态运行时/Foundation/ICU 等第三方代码未重复生成。
