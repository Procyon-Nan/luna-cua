# Codex CU 覆盖层与光标（Rust / Swift helper）

本文件汇总当前包内 Rust window2 helper 与 Swift helper 的光标、状态条、覆盖层与 Appshot 呈现组件。证据来源：Rust `codex-computer-use.exe` 0.8.8 与 Swift `codex-computer-use-swift.exe` 0.8.8 的字符串/类型元数据。两个 0.8.8 helper 的行为字符串与 0.8.6 一致；Rust 版有少量函数布局变化，Swift 版代码段逐字节相同，覆盖层行为规格不变。

## 一、Rust helper 覆盖层

### 1. 窗口与运行时

```text
CodexComputerUseCursorOverlay     窗口类名
CodexComputerUseSystemCursorManager
computer-use-status-pillset       托盘/状态条标识
Codex is using your computer
Esc to cancel
```

渲染技术在当前版本为：

- D3D11 设备 + Direct2D 工厂/设备；
- `Windows.UI.Composition.Compositor`、DesktopWindowTarget、D3D 表面/画刷；
- 绘制光标形状、移动/按压动画、状态条、边缘呼吸、流光、遮罩；
- `DwmFlush` 同步合成。

字符串可见的构建步骤：

```text
create Windows.UI.Composition compositor
create composition rendering device
cast compositor desktop interop
CreateDesktopWindowTarget failed
create cursor composition root
size cursor composition root
create cursor drawing surface
create cursor surface brush
set cursor brush stretch
create cursor motion visual / sprite visual
set cursor initial motion rotation / scale / opacity
create cursor motion property set
create cursor path geometry / open path geometry / close path geometry
create display overlay root
create status text surface / brush / visual
create pill rounded geometry / shadow mask
create border pulse / shimmer mask gradient
```

### 2. 系统光标管理器（独立进程）

`--system-cursor-manager` 由 helper 自身 exe 启动，避免主进程崩溃后系统光标永久保持被替换状态：

- 命名事件：`Local\CodexComputerUseSystemCursorManager-<pid>-{suppress,restore,shutdown,ready,ack}`；
- 操作：`suppress` 隐藏真实系统光标并换成透明光标，`restore` 恢复，`shutdown` 退出；
- 父进程句柄监视：父进程退出自动 restore；
- 显示器配置变化/系统恢复后：`reset system cursors from active Windows cursor schemes`、`re-suppress system cursor after display change`、`system cursor restores`；
- 错误：`system cursor manager did not become ready`、`did not ack <op>`、`exited with <code> before acking`、`failed to shut down`、`failed to restore system cursor while dropping manager state: ...`。

### 3. 设备丢失恢复与截屏排除

```text
_cursor overlay rendering operation failed after likely device loss; recreating overlay window: <err>
retry cursor overlay rendering operation after recreate: <err>
recreate cursor overlay after <n>
after destroying stale cursor overlay window
recreate cursor overlay window
```

- 硬件设备失败时用 WARP 软件渲染回退；
- 环境变量 `CODEX_CUA_CURSOR_FORCE_WARP` 强制 WARP；
- 截取屏幕时：

```text
exclude display overlay from captures
show cursor overlay windows
raise display overlay
raise cursor overlay
```

即 WGC 捕获会排除覆盖层，模型看到的是未受覆盖层污染的目标窗口画面，而用户看到虚拟光标/状态条。

### 4. 多显示器/DPI/动画

```text
resize cursor overlay for target DPI
resize cursor overlay for DPI
resize overlay windows for virtual desktop
resize overlay bounds
resize overlay windows
raise resized overlay windows
create display fade root
create cursor path animation / segment
set cursor motion path point
initialize cursor path point / derived path point
stop cursor / start cursor / bind cursor
```

光标移动有独立路径分段动画；状态条显示“Codex is using your computer / Esc to cancel”。

## 二、Swift helper 窗口光标与 Appshot

Swift helper 是当前 `windows_3` 与宿主 Appshot 捕获系统的呈现实现，类型与源文件：

```text
ComputerUseWindows/CompositionOverlay.swift
ComputerUseWindows/User32OverlayWindow.swift
ComputerUseWindows/WindowsComputerUseOverlay.swift
ComputerUseWindows/WindowsCursorTransition.swift
ComputerUseWindows/WindowsWindowCursor.swift
ComputerUseWindows/WindowsAppshotCoordinator.swift
ComputerUseWindows/WindowsAppshotTransitionDriver.swift
Animation/AnimationCoordinator.swift
Animation/AnimationFrameSource.swift
Animation/WindowsAnimationActor.swift
UIComposition/CompositionCommitClock.swift
UIComposition/WindowsUICompositionABI.swift
```

### 1. 光标呈现

类型：

```text
WindowsWindowCursor / WindowsCursorPresenter / WindowsCursorRenderer
WindowsCursorTransition / WindowsCursorTransitionDriver / WindowsCursorPose
WindowsCursorAppIdentity / WindowsCursorProcessIdentityPruner
WindowsCursorInteractionGate
CursorVisibilityConfiguration / CursorVisibilityModel / CursorVisibilityState
CursorTransitionMotion / CursorTransitionVisualTargets / CursorVisual
CursorScootDeformation
OverlayColor / OverlayPalette / OverlayLayoutDirection / OverlayStrings
OverlayPresentation
```

- `WindowsCursorAppIdentity` / `WindowsCursorProcessIdentityPruner`：按目标应用/进程维护光标归属，避免在错误应用上显示代理光标；
- `WindowsCursorInteractionGate`：交互门控，用户接管/输入时暂停/隐藏代理光标；
- `WindowsCursorTransition` / `CursorScootDeformation`：光标过渡与挤压动画；
- `WindowsUICompositionABI` + `CompositionCommitClock`：直接调用组合 ABI 并控制提交节拍；
- `WindowsWindowEventPublisher` / `WindowsWindowEventPopupLifecycle`：窗口事件（open/close/focus）及提示弹窗生命周期；
- 虚拟光标与真实系统输入分离：光标呈现位置不改变实际点击坐标；真正点击仍通过 `WindowsInputPoint`/SendInput 在目标位置注入。

### 2. Appshot 捕获与转场

Appshot 不是模型 tool，而是宿主的窗口截图/呈现子系统：

```text
WindowsAppshotCoordinator
WindowsAppshotCapturePipeline / WindowsAppshotCapturePlatform / WindowsAppshotCaptureSession
WindowsAppshotTransitionDriver / WindowsAppshotTransition
WindowsAppshotPreparedContent / WindowsAppshotPresentationSession
WindowsAppshotHotkeyController / WindowsAppshotHotkeyEvent
WindowsAppshotLayoutState / WindowsAppshotDeadline
WindowsAppshotAuxiliaryOperationTracker
WindowsAppshotAccessibility / WindowsAppshotAccessibilityCapture
WindowsAppshotApprovalTarget
```

协议支持：

- `get_appshot_target`、`capture_appshot`；
- `prepare_appshot_capture` → `begin_appshot_capture` / `begin_prepared_appshot_capture` / `cancel_prepared_appshot_capture`；
- `load_appshot_capture_source`、`complete_appshot_capture`、`finish_appshot_capture`；
- `set_appshot_hotkey`、`handle_appshot_hotkey_event`；
- `get_capture_border_access` / `request_capture_border_access`（`windows_capture_border_access_v1`）。

类型字段：

```text
transitionSnapshotFrame / transitionSnapshotURL / transitionSnapshotHeight
destinationBackgroundColor / destinationCornerRadius / destinationContentFrame
destinationFrame / destinationProcessId / destinationWindowHandle
destinationPrimaryTextColor / displayScaleFactor / sourceCornerRadius
animationDuration / transitionSpringDampingFraction / transitionSpringResponse
preparedTransitionToken
```

错误：`Appshot source frame must have positive finite dimensions`、`Appshot destination frame must have positive finite dimensions`、`Codex Appshot process cache` 等。

### 3. 捕获边框权限

- `request_capture_border_access` / `get_capture_border_access` 返回状态；
- 状态枚举可见：`deniedBySystem`、`notDeclaredByApp`、`deniedByUser`、`userPromptRequired`、`allowed`；
- 失败后 `window event popup` 可能展示权限引导；权限状态与 `WindowsCaptureBorderAccess` / `CaptureBorderAccessCompletion` 类型对应。

## 三、对 luna-cua 的参考边界

1. 覆盖层要独立于捕获结果：截图前排除自身，避免模型把虚拟光标/状态条当成目标内容；
2. 系统光标修改必须放在可被父进程死亡触发的独立进程/机制里，防止崩溃后无法恢复；
3. 覆盖层显示坐标、真实输入坐标和截图坐标三者分别维护；
4. 多显示器/DPI 变化、设备丢失、系统恢复都是必须显式重建/恢复的状态事件；
5. 状态条明示“正在使用电脑 / Esc 取消”可降低用户接管成本。
