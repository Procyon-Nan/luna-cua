# Skydive Windows 客户端分析报告

调查日期：2026-12-20
分析对象：Windows 版 Codex App `OpenAI.Codex 26.1215.5372.0`（x64）内的 `app/resources/skydive/`
分析方式：本机 MSIX 安装目录静态分析；辅助样本为同版本 `resources/cua_node`、`resources/app.asar`、`resources/webview.asar`、`AppxManifest.xml`
证据边界：未在登录账号环境中启动 Skydive，未抓取真实信令、WebRTC 流量或 app-server 交互。

## 证据标记

本文用以下标记区分结论来源：

- **【实测/包内】**：直接来自本机安装包的文件、PE 元数据、导出/导入表、字符串、错误文案或 SQL schema。
- **【推断】**：由多个包内事实组合得出的架构判断。
- **【未决】**：二进制中没有直接证据或需要在运行环境验证的部分。

## 一、结论摘要

Windows 版 Codex App 已内置完整 Skydive 客户端，位于 `app/resources/skydive/`。该客户端使用 Swift 工具链编译、以 WinUI 3 / Windows App SDK 构建界面，是原生 Windows 应用，并与同一个 ChatGPT 宿主集成。

核心特征：

- 主程序 `Skydive.exe` 为 x64 Swift 二进制，含完整 `.sw5*` Swift 反射元数据段；依赖 `Microsoft.UI.Xaml`、`Foundation`、Swift 运行时、D3D11/DXGI/D2D1/DComp、Windows Graphics Capture、Media Foundation、WASAPI 等原生接口。
- `SkydiveRTC.dll` 是独立的原生 WebRTC 封装库，导出 25 个 `skydive_rtc_*` C ABI 函数，内部包含 libwebrtc、BoringSSL、Opus 等代码；Windows 上使用它替代 macOS 包的 LiveKitWebRTC 动态库。
- 宿主通过 `AppxManifest.xml` 注册独立的 `Skydive` 应用入口（`ChatGPT.exe --open-skydive`）、执行别名 `openai-skydive-taskbar.exe -> app/resources/skydive/Skydive.exe` 和 `com.microsoft.windows.copilotkeyprovider` 扩展；`app.asar` 主进程把 `--open-skydive` 路由到 `openNativeCompanion`，并启动 `resources/skydive/Skydive.exe`。
- 宿主与 Skydive 之间有独立的本地命名管道设置协议（`\\.\pipe\codex-skydive-<随机十六进制>`）；Skydive 还支持 `--standalone`，通过 `codex app-server` 的 `--listen stdio://` 方式启动。
- 采集侧使用 Windows Graphics Capture 与 DXGI Output Duplication，输入侧使用 `SendInput`、`SetWindowsHookExW`、`GetAsyncKeyState`、`RegisterHotKey`、`ToUnicodeEx` 等；同时包含 `Skydive.exe` 内嵌的 Win32/D3D/MediaFoundation 桥接代码。
- 数据通道事件、命令 DSL、任务/历史/记忆存储、账户与用量限制、双 Esc 停止、物理输入抢占、安全自动审查、录制与诊断等功能与 macOS 版本同源；Windows 包内甚至保留了共享源码中的部分 macOS 文案和模块类型。
- 本地持久化使用多个 SQLite 数据库（`skydive.sqlite3`、`activity.sqlite3` 等）及 DPAPI（导入 `CryptProtectData` / `CryptUnprotectData`）保护敏感字段。

## 二、分析对象与样本

### 2.1 安装位置与文件规模

`OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0/app/resources/skydive/` 共 312 个文件，合计 `151,878,632` 字节。

| 文件/目录 | 大小 | 说明 |
| --- | ---: | --- |
| `Skydive.exe` | `13,391,664` B | 主程序，SHA-256 `ab09d43ff8fad9bbf51a88c15612a996553191fd45f7c7cdb2a9dd2d5501cb6b` |
| `SkydiveRTC.dll` | `10,467,120` B | WebRTC 封装库，SHA-256 `253560043cc23a5ce73326c6af060e117e9caa5cbdb5cbf60ada4057870a1ba3` |
| `Skydive.xaml` | `17,320` B | 主 composer/状态 UI 资源 |
| `resources.pri` | `2,278,400` B | WinUI 资源索引 |
| `SkydiveWelcome.mp4` / `SkydiveFinish.mp4` / `SkydiveStopping.mp4` | `7,405,025` / `1,198,940` / `269,380` B | 引导流程视频 |
| `SkydiveAppIcon.ico` / `SkydiveRunning.ico` / `SkydivePreview.ico` | `143,020` / `68,021` / `231,271` B | 应用图标与任务栏图标 |
| `CUACursor.tiff` | `3,584` B | 光标资源 |
| `Chord.bin` | `33,972` B | 引导音效资源 |
| `startUpdated.wav` / `endUpdated.wav` | `138,548` / `147,908` B | 语音提示音 |
| Swift/WinUI 运行库 | 46 个 DLL + 多语言 `.mui` 资源 | `Foundation*.dll`、`swift*.dll`、`Microsoft.UI.Xaml*.dll`、`Microsoft.WindowsAppRuntime.dll` 等 |

XAML 资源文件：`Skydive.xaml`、`ComposerMaterial.xaml`、`Feedback.xaml`、`NoticePill.xaml`、`ReceiptPractice.xaml`、`TaskActivity.xaml`、`TaskNotes.xaml`、`TaskPill.xaml`、`TaskWorkingTitle.xaml`、`Welcome.xaml`。

### 2.2 `Skydive.exe` PE 结构

| 项 | 值 |
| --- | --- |
| 架构 | PE32+ x86-64 |
| 节 | `.text` `0xa231e9`、`.rdata` `0x173572`、`.data` `0x77468`、`.pdata` `0x39810`、`.rsrc` `0x24b50`、`.reloc` `0x13618`，另有完整 `.sw5*` Swift 元数据段 |
| 导入 DLL | 93 个（见下） |
| 版本资源 | `FileVersionInfo` 的 ProductName/FileVersion/OriginalFilename 等字段均为空 |
| 源码路径字符串 | 82 个不同的 `.swift` 路径，覆盖 `SkydiveWindows/`、`SkydiveSessions/`、`SkydiveEngines/`、`DesktopControl/`、`SkydiveTransceiver/`、`DesktopCapture/`、`SQLite/`、`SystemPackage/` |

导入表中可直接确认的能力类别：

- 窗口/UI：`Microsoft.UI.Xaml` / `Microsoft.WindowsAppRuntime`（WinUI 3）、`dcomp.dll`、`dwmapi.dll`、`DWrite.dll`（DirectWrite）、`COMCTL32`、`SHELL32`、`SHLWAPI`、`OLE32/OLEAUT32`；
- 图形/捕获：`d3d11.dll`（`D3D11CreateDevice`、`MFCreateDXGIDeviceManager`）、`dxgi.dll`（`CreateDXGIFactory1`、`DuplicateOutput`、`IDXGIOutputDuplication`、`AcquireNextFrame`）、`d2d1.dll`、Windows.Graphics.Capture 接口名 `GraphicsCaptureItem` / `Direct3D11CaptureFramePool` / `GraphicsCaptureSession`；
- 媒体：`MFPlat.DLL`、`MFReadWrite.dll`、`MMDevAPI.DLL`（`IMMDeviceEnumerator`、`IAudioClient`）、`msdmo.dll`、`WINMM.dll`；
- 输入：`USER32.dll` 的 `SendInput`、`SetWindowsHookExW`、`CallNextHookEx`、`UnhookWindowsHookEx`、`GetAsyncKeyState`、`GetKeyState`、`GetLastInputInfo`、`RegisterHotKey`、`UnregisterHotKey`、`ToUnicodeEx`、`MapVirtualKeyExW`、`SetCapture`/`ReleaseCapture`、`SetWindowDisplayAffinity`、`GetCursorPos`/`GetPhysicalCursorPos`、`SetForegroundWindow`/`AllowSetForegroundWindow`、`SetWinEventHook`、`EnumWindows`；
- 安全/身份：`CRYPT32.dll` 的 `CryptProtectData`/`CryptUnprotectData`/`CryptHashCertificate2`，`WTSAPI32.dll` 的 `WTSRegisterSessionNotification`/`WTSUnRegisterSessionNotification`、`OpenProcessToken`；
- 进程：`CreateProcessW`、`OpenProcess`、`GetProcessId`、`ShellExecuteW`、`GetSaveFileNameW`、`GetFileVersionInfo` 等。

字符串证据表（RVA）：

| 关键字 | RVA |
| --- | --- |
| `Usage: Skydive.exe --standalone` | `0xa504f0` |
| `com.openai.skydive.windows` | `0xa48a00` |
| `SKYDIVE_SETTINGS_SOCKET` | `0xa4a8c0` |
| `SKYDIVE_SETTINGS_TOKEN` | `0xa4a8e0` |
| `OpenAI.Skydive.Taskbar.` | `0xa50c90` |
| `Skydive.JumpList` | `0xa50fe0` |
| `https+skydive-v1://chatgpt.com/realtime/sd` | `0xad9070` |
| `Reserved WebRTC channel did not open. Trying a regular offer.` | `0xa43fd0` |
| `computer.commands` | `0xa32330` |
| `computer.command.results` | `0xa323d0` |
| `computer.input.nack` | `0xa794b0` |
| `input.text.append` | `0xa323b0` |
| `review_cancelled` | `0xa79670` |
| `skydive.sqlite3` | `0xa77620` |
| `activity.sqlite3` | `0xa7c0c0` |
| `Skydive tasks and files exceed the 7 MiB bootstrap limit.` | `0xa6dde0` |
| `CREATE TABLE history_blobs (` | `0xa6fef6` |
| `Skydive input exceeds the server` | `0xa79610` |
| `Allow Screen Recording to see your screen` | `0xa7e510` |
| `Skydive blocked an action.` | `0xa44b80` |
| `SkydiveTransceiver/TransceiverPeerWindows.swift` | `0xad8350` |
| `DesktopControl/DesktopCommandRunner.swift` | `0xac23a0` |

### 2.3 `SkydiveRTC.dll`

- PE32+ x86-64，`.text` `0x8b6354` 字节，`.rdata` `0x1060f0` 字节。
- 导入 `ws2_32.dll`、`crypt32.dll`、`iphlpapi.dll`、`winmm.dll`、`ole32.dll`、`msdmo.dll`、VC 运行库。
- 导出表共 25 个符号，全部使用 `skydive_rtc_` 前缀：

```text
skydive_rtc_create_v3 / create_v4 / create_v5
skydive_rtc_destroy
skydive_rtc_generate_certificate
skydive_rtc_offer / answer / try_answer / ready
skydive_rtc_send_v2
skydive_rtc_audio_ready / audio_v2
skydive_rtc_configure_video / admit_video / video / video_result / finish_video
skydive_rtc_video_bitrate / buffered_bytes / take_keyframe_request
skydive_rtc_statistics_v2 / statistics_v3 / statistics_v4
skydive_rtc_watch_reservation / unwatch_reservation
```

- 内部字符串包含 `webrtc::AudioDeviceModuleImpl`、`PeerConnection`、`direct_send_time`、`transport-wide-cc-02`、`abs-capture-time`、`video-timing`、`generic-frame-descriptor-00`、`color-space`、`video-layers-allocation00`、VP8/VP9/H.264/AV1 编码器名称、Opus、BoringSSL、AEC3/AGC2 等，确认它是 libwebrtc 的 Windows 构建与 Skydive 专用 C ABI 包装层。
- 【推断】导出函数名对应的职责：`create_*` 建立 PeerConnection 与音视频/数据通道；`offer`/`answer`/`try_answer`/`ready` 完成 SDP 交换；`watch_reservation`/`unwatch_reservation` 处理预留 WebRTC 通道；`admit_video`/`video`/`finish_video`/`video_result` 控制视频帧注入与编码反馈；`audio_ready`/`audio_v2` 控制上行音频；`send_v2` 发送 data channel 消息；`statistics_v*`、`buffered_bytes`、`video_bitrate`、`take_keyframe_request` 用于统计、背压和关键帧请求。具体参数签名未从调用点恢复。

## 三、ChatGPT 宿主集成

### 3.1 MSIX 清单注册

`AppxManifest.xml` 中新增独立应用项：

```xml
<Application Id="Skydive"
             Executable="app/ChatGPT.exe"
             EntryPoint="Windows.FullTrustApplication"
             uap10:Parameters="--open-skydive">
  <uap:VisualElements DisplayName="Skydive" Description="Skydive"
      Square44x44Logo="app/resources/skydive/Square44x44Logo.png"
      Square150x150Logo="app/resources/skydive/Square150x150Logo.png"
      BackgroundColor="transparent" />
  <Extensions>
    <uap5:Extension Category="windows.appExecutionAlias"
                     Executable="app/resources/skydive/Skydive.exe">
      <uap5:AppExecutionAlias>
        <uap5:ExecutionAlias Alias="openai-skydive-taskbar.exe" />
      </uap5:AppExecutionAlias>
    </uap5:Extension>
    <uap3:Extension Category="windows.appExtension">
      <uap3:AppExtension Name="com.microsoft.windows.copilotkeyprovider"
                         Id="Skydive" PublicFolder="assets"
                         DisplayName="Skydive" Description="Skydive" />
    </uap3:Extension>
  </Extensions>
</Application>
```

同版本 `app.asar` 的 `package.json` 包含：

```json
"codexSkydiveExecutionAlias": "openai-skydive-taskbar.exe"
```

### 3.2 主进程启动与路由

`app.asar` 中新增/更新的主进程 bundle（`early-bootstrap-134-333fe1a914b3e06c.js`、`early-bootstrap-928-637412daeb80e1d4.js`）包含：

- 常量 `--open-skydive`；命令行解析在 Windows 上遇到该参数时生成 `{source:"skydive", url:o, route:{kind:"openNativeCompanion"}}`。
- `openNativeCompanion` 在 Windows 上启动伴生应用，打包环境下解析到 `resources/skydive/Skydive.exe`。
- 启动分支调用原生接口 `launchSkydive({alias: e, pipeId: c, expectedImage: r})`；`alias` 来自 `codexSkydiveExecutionAlias`（`openai-skydive-taskbar.exe`），同时创建本地命名管道并等待 Skydive 连接。
- 直启/调试分支要求绝对路径 `CODEX_CLI_PATH`，向 Skydive 传入环境变量：

```text
CODEX_HOME
CODEX_CLI_PATH
SKYDIVE_SETTINGS_SOCKET
SKYDIVE_SETTINGS_TOKEN
SKYDIVE_HELPER           (1 / 0)
SKYDIVE_BACKGROUND_LAUNCH (1 / 0)
```

- 启动后宿主向设置管道发送 `{home, token}` 行；后续管道消息使用换行分隔 JSON。
- 打包启动失败或进程在窗口打开前退出时抛出 `Skydive exited during launch.` / `Skydive exited before its window could be opened.`。

【推断】Windows 上台前入口走 `launchSkydive` 的 `ExecutionAlias` 路径，开发/调试环境走 `resources/skydive/Skydive.exe` 直启路径；两条路径都通过命名管道与宿主设置 UI 通信。

### 3.3 设置命名管道协议

【实测/包内】主进程 bundle 内的设置控制器（`ezU` 等）定义：

- Windows 管道名：`\\.\pipe\codex-skydive-<randomBytes(16).toString("hex")>`；
- 随机握手 token：`randomBytes(32).toString("hex")`；
- 注册消息：`agent-ready <...>`、`open-composer`、`open-settings`、`remove-mini-shortcut <key>`；
- 请求消息（宿主 → Skydive）：

```json
{"sequence": 0, "open": true, "sidebar": true, "anchor": "...", "reveal": true, "onboardingPromo": "..."}
{"sequence": 0, "stop": true, "anchor": "..."}
{"sequence": 1, "refresh": false, "id": "control-id", "value": "..."}
{"sequence": 0, "login": {...}, "miniShortcut": "..."}
{"sequence": 0, "handoff": true}
```

- 状态/设置消息（Skydive → 宿主）由 Zod schema（`ezW`、`ezN`）校验，字段包括：
  - `sequence`、`visible`、`working`、`returning`、`settingsReady`、`canReopen`、`supportsReveal`、`error`；
  - `sections[]`：`title` + `controls[]`；control 字段有 `id`、`label`、`kind`（`toggle|choice|slider|text|action|info|shortcut`）、`value`、`enabled`、`hint`、`isHintSearchable`、`choices[]`、`minimum`/`maximum`/`step`、`clearActionID`、`isDeleteAction`、`shortcutLabel`、`shortcutAction`；
  - `sequence: -1` 用于状态帧；带 `measureLauncher` 时宿主回写 `{sequence, anchor}`；
  - `event` 字段的消息被宿主忽略。
- 宿主在合并设置项时会把来自旧名称的标签替换为 Skydive（`Open Hyperdrive` → `Open Skydive`、`Stop Hyperdrive` → `Stop Skydive`、`Applies next time you stop Hyperdrive.` → `Applies next time you stop Skydive.`）。

### 3.4 Webview 设置界面

`webview.asar` 中 `/<settings/native-companion>` 路由与若干异步 chunk 包含 Skydive 集成：

- 文案/条目：`Meet Skydive`、`Open Skydive`、`Skydive settings`、`Skydive composer`、`settings.nav.skydive`、`settings.overview.skydive`、`skydive.update.title`、`skydive.update.description`；
- 设置项：`clearMemory`/`clearHistory` 对应 “Clear task memory” 与说明 “Clear shared notes and task history for this account on this device”；`cursorSpeed` 选项 `Deliberate`/`Balanced`/`Fastest`；`virtualKeyboardInput` 标题 “Type to Skydive while it works”；`launcherShortcut` 标题 “Hotkey”；录制相关 control id `saveVideo`、`saveVoiceAudio`、`recordingFolder`、`openRecordingsFolder`；
- 调试设置项：`Open Skydive`、`Skydive composer`；
- 前端同时保留 macOS 文案（例如 `skydive.update.description` 说明在 Mac 上实时工作、`instructionsPlaceholder` 中的 `~/Documents/Skydive` 仅在 `navigator.platform === "macOS"` 时使用），Windows 原生设置窗口负责实际平台呈现。

### 3.5 独立模式与任务栏

- `Skydive.exe --standalone`：Usage 字符串 `Usage: Skydive.exe --standalone`；独立模式相关错误：
  - `Could not open this profile. Check whether Skydive is already running.`
  - `Codex didn't return a valid ChatGPT user and workspace.`
  - `Set CODEX_CLI_PATH to the full path of codex.exe and try again.`
  - `Set CODEX_HOME to an absolute profile directory.`
- 独立模式与宿主语言中的 `app-server --listen stdio://` 对应，通过 `codex app-server` 获取账户/工作区/引擎能力。
- `Skydive.exe --taskbar-action <action>`：支持任务栏动作/JumpList；相关字符串 `OpenAI.Skydive.Taskbar.`、`Skydive.JumpList`、`Could not publish Skydive taskbar commands: `、`TaskbarFocusWindows`、`Shell_SecondaryTrayWnd`、`ApplicationManager_DesktopShellWindow`、`Windows.UI.Core.CoreWindow`、`Microsoft.Windows.ShellExperienceHost_cw5n1h2txyewy`。
- `resources/skydive/SkydiveAppIcon.ico`、`SkydiveRunning.ico`、`SkydivePreview.ico` 对应任务栏图标；`Chord.bin`、`startUpdated.wav`、`endUpdated.wav` 对应引导/状态音效。

## 四、模块与源码结构

【实测/包内】`Skydive.exe` 保留了大量 Swift 源文件路径与类型元数据，按目录分组：

| 模块 | 源文件/类型示例 | 职责推断 |
| --- | --- | --- |
| `SkydiveWindows/` | `SkydiveWindow.swift`、`ConversationWindows.swift`、`ConversationWindows+Display.swift`、`ConversationWindows+Transceiver.swift`、`EngineWindows.swift`、`PhysicalInputMonitorWindows.swift`、`TaskRunWindows.swift`、`TaskWorkspaceWindows.swift`、`ToolWindowWindows.swift`、`AccountWindows.swift`、`StartupSettingsWindows.swift`、`FeedbackWindowWindows.swift`、`LocalMediaWindows.swift`、`MemorySampleWindows.swift`、`SkydiveUsageLimit.swift`、`WebSocketLog.swift`、`DrawingDiagnostics.swift`、`SkydiveWindow+Drawings.swift` | WinUI 窗口、composer、设置、引导、任务面板、反馈、用量提示、本地媒体/录制、日志与覆盖绘制 |
| `SkydiveEngines/` | `SessionStartupSettings.swift`、`PrimaryDotCache.swift`、`EngineStore.swift` | 引擎配置、启动设置、`Primary` 端点缓存、引擎选择与凭据状态 |
| `SkydiveSessions/` | `SkydiveAppSession.swift`、`TransceiverOpening.swift`、`AppSessionArchive.swift`、`AppServerConversation.swift`、`SessionLifecycleHost+Composer.swift`、`SessionSteering.swift`、`SessionSubmission.swift`、`SessionTasks.swift`、`LegacySessionTasks.swift`、`TaskCheckpoint.swift`、`DiskQueue.swift`、`DisplayFrameFence.swift`、`LauncherPrompt.swift`、`PendingAudioPrompt.swift`、`ComposerActivity.swift`、`CommandFeedback.swift`、`ConversationHost+Commands.swift` | 会话生命周期、WebRTC 建连、任务/检查点/队列、语音与文本提交、抢占/steering、显示帧栅栏、命令反馈 |
| `DesktopControl/` | `DesktopPointerWindows.swift`、`DesktopPointer.swift`、`DesktopKeyboardWindows.swift`、`DesktopKeyboard.swift`、`DesktopEventSessionWindows.swift`、`DesktopCommandRunner.swift`、`ClickPacing.swift`、`RecentCommands.swift`、`LiteralTiming.swift`、`DesktopDrawingPresenterWindows.swift`、`DesktopDrawingPresenter+Context.swift`、`DesktopCanvasStore.swift`、`DrawingScene.swift`、`DrawingHostWindows.swift`、`DrawingSurfaceWindows.swift`、`RasterInkViewWindows.swift`、`RasterInkLabelWindows.swift`、`InkMotion.swift`、`InkPlayback.swift`、`InputDeviceWindows.swift`、`LauncherShortcutWindows.swift`、`CanvasDocumentWindows.swift` | Windows 桌面指针/键盘、输入事件、命令执行、点击节奏、光标提示、画布/墨迹/绘制呈现、启动快捷键 |
| `DesktopCapture/` | `BlossomTiming.swift` | 捕获/视觉动画计时（具体结构未恢复） |
| `SkydiveTransceiver/` | `TransceiverPeerWindows.swift` | Windows 上对 `SkydiveRTC.dll` 的 Swift 封装，PeerConnection/Transceiver 生命周期 |
| `SQLite/` | `Authorization.swift`、`Context.swift`、`Table.swift`、`Index.swift`、`Updates.swift`、`Value.swift`、`PreparedStatement.swift`、`Token.swift`、`ClientDataKey.swift` | SQLite 访问层与客户端数据密钥 |
| `SystemPackage/` | `FilePathWindows.swift`、`FilePathString.swift` | Windows 路径处理 |

UI 类型名与 XAML 文件名对应：`TaskActivity.xaml`、`TaskNotes.xaml`、`TaskPill.xaml`、`TaskWorkingTitle.xaml`、`NoticePill.xaml`、`ComposerMaterial.xaml`、`Feedback.xaml`、`ReceiptPractice.xaml`、`Welcome.xaml`。

另有一些 macOS 专属文案和类型编译进 Windows 二进制，例如 `Allow Accessibility to control your Mac`、`This is a standard macOS desktop which may have multiple spaces open.`、`Choose This Mac to connect`；这些表明 Windows 与 macOS 共用 Swift 源码与字符串资源，运行时按平台分支选择行为。

## 五、双工通信架构

### 5.1 传输层

【实测/包内】关键常量：

- 信令地址：`https+skydive-v1://chatgpt.com/realtime/sd`
- 自定义 scheme：`https+skydive-v1`
- 请求头：`X-Skydive-Preview`
- 协议尾缀：`) SkydiveEvents/1`（附近另有 `Skydive (Windows)` 标识）
- 预留/回退：
  - `Skydive WebRTC reservation v1`
  - `ReservedOffer` 相关类型/字符串
  - `Reserved WebRTC channel did not open. Trying a regular offer.`
  - `installReservedAnswer(_:)`
  - `Transceiver refused the WebRTC reservation (STUN ...`
  - `Missing or expired WebRTC reservation.`
  - `Could not process the protected WebRTC reservation.`
  - `Invalid WebRTC reservation size.`
  - `Invalid WebRTC reservation.`
- 错误与超时：
  - `Cannot initialize the WebRTC connection.`
  - `Invalid WebRTC answer.`
  - `Timed out waiting for Skydive session.created.`
  - `Skydive closed before session.created.`
  - `Skydive session.created did not match the WebRTC answer.`
  - `Failed opening the Transceiver channel.`
  - `Failed gathering WebRTC candidates.`
  - `This peer has already been used.` / `This offer has already been used.`
  - `Too many queued Transceiver replies.`
  - `The Skydive offer exceeds the 10 MiB limit.`
  - `Invalid Transceiver signaling URL.`
- 重连与状态：
  - `Reconnecting in ... (Escape cancels).`
  - `Reconnect cancelled`
  - `Reconnect waiting for the launcher`
  - `Skydive app server confirmed session.created`
  - `WebSocket close reason: ` / `WebSocket close code: ` / `Connection error during ...`
  - `WebRTC ICE: closed locally` / `WebRTC peer: closed locally`
  - `preparing Transceiver` / `Connected to Transceiver over WebRTC`
  - 事件枚举：`client_closed`、`server_closed`、`protocol_error`、`expired`、`unsupported_event`
- 遥测/统计字段：
  - 建连：`offer_to_answer_ms`、`offer_to_channel_ms`、`channel_to_created_ms`、`offer_to_data_channel_open_ms`、`data_channel_open_to_session_created_ms`、`used_reservation`、`reservation_ready`、`reservation_failed`、`typing_connecting`
  - 采集/按键：`SKYDIVE_WINDOWS_TIMING`、`SKYDIVE_WINDOWS_PICTURE_TIMING`、`SKYDIVE_WINDOWS_TEXT_TIMING`、`submit_to_accepted_ms`、`accepted_to_action_ms`、`picture_to_ready_ms`、`picture_to_first_post_ms`、`ready_instant_ms`、`picture_accepted`、`peer_keyframe_requested`、`graphemes_upper_bound`
  - 网络：`packet_loss_fraction`、`retransmission_fraction`、`media_demand_bps`、`packet_send_delay_ms`、`video_packet_send_delay_ms`、`previous_packet_send_delay_ms`、`retransmissions`、`jitter`、`upload_backlog`、`available TX %.1f kb/s`

【推断】建连顺序与 macOS 版同类：获取 `/backend-api/tbo/primary` 配置与账号访问检查 → `SkydiveRTC.dll` 创建 PeerConnection/本地证书并收集 ICE candidates → 向 `chatgpt.com/realtime/sd` 交换 offer/answer（优先尝试 reservation，失败回退普通 offer）→ ICE/DTLS/SCTP 建立后等待 `session.created` 并与 WebRTC answer 校验 → 进入媒体/事件双工。

### 5.2 媒体上行：屏幕

【实测/包内】Windows 采集路径：

- Windows Graphics Capture：`GraphicsCaptureItem`、`Direct3D11CaptureFramePool`、`GraphicsCaptureSession`、`CreateCaptureSession`、`IsCursorCaptureEnabled`、`GraphicsCaptureAccess`、`GraphicsCaptureAccessKind`、`GraphicsCaptureDirtyRegionMode`；
- DXGI Desktop Duplication：`IDXGIOutputDuplication`、`DuplicateOutput`、`AcquireNextFrame`、`CreateDXGIFactory1`、`D3D11CreateDevice`、`IMFDXGIDeviceManager`、`MFCreateDXGIDeviceManager`、`MFCreateDXGISurfaceBuffer`；
- 编码/媒体：`MFReadWrite`、Media Foundation `IMFMedia...`/MediaFoundation 类型、Direct3D11 纹理、D2D1、DirectComposition、DirectWrite；
- 显示与帧：
  - `DisplayFrameFence`、`DisplayInputWindows`、`DisplayCursor`、`ConversationCapture`、`TransceiverFrameMetadata`、`TransceiverAudioSpan`
  - 多显示器说明：`Skydive shares the display under your pointer. It also sends thumbnails of the others and can switch to a full view of any display.`
  - 显示切换：`Display IDs in thumbnail order (left,top,right,bottom in ...)`、`Active view at top left (...)`、`Thumbnails may be stale or gray...`、`Switched displays on the current video track.`、`Released held input while waiting for a new display frame.`、`Verify the selected display before resuming.`
  - 光标捕获：`IsCursorCaptureEnabled`、`CursorTreatment`（`system` / `clickEffects` / `playground`）、`BlossomCursorState`、`SkydiveCursorFlight`、`BlossomRotation`、`SkydiveCursorFrame`、`SkydiveCursorMotion`
  - 诊断：`DrawingDiagnostics`、`Screenshot writer fell behind; subsequent frames are not recorded.`、`Drawing screenshots reached their 64 MB limit...`

【推断】Windows 版以 WGC 与 DXGI Desktop Duplication 两条路径采集屏幕，使用 D3D11 共享纹理进入 Media Foundation 编码链路；多显示器模式向模型发送当前活动显示器的完整画面与其他显示器的缩略图，并维护每个显示器的绘制状态。

### 5.3 媒体上行：音频

- 音频接口类型：`IMMDeviceEnumerator`、`IAudioClient`、`AudioDevice`、`LocalMediaWindows`、`ConversationAudio`、`Audio Source AudioCodec`、`MicrophoneFeedback`、`MicrophoneDelivery`、`PendingAudioPrompt`。
- 音频设置：`Include microphone in recordings`、`skydive.recording`、`recording_microphone`、`recording_trailing_seconds`、`Microphone muted`、`Starting voice`、`Voice unavailable`。
- 麦克风隐私提示：`When your mic is on, Skydive sends audio to OpenAI. This can include conversations nearby.` / `Continue without voice` / `Allow microphone access to use voice`。
- 远端音频：`MediaPlayerElement`、`startUpdated.wav`、`endUpdated.wav`、`RecordingAudioSpoolWindows`、`Trim buffered recording audio`。

【推断】输入侧通过 `SkydiveRTC.dll` 的 `audio_ready` / `audio_v2` 接收 PCM/Opus 音频并推送到 libwebrtc 音频轨；本地语音与系统/麦克风录音分别由 WASAPI（`IMMDeviceEnumerator`/`IAudioClient`）和 `SkydiveRTC.dll` 处理。具体采样率、声道数和重采样路径需动态或反汇编确认。

### 5.4 下行语音与数据通道

- 下行语音播放与麦克风/设备管理封装在 `SkydiveTransceiver/TransceiverPeerWindows.swift` 与 `SkydiveRTC.dll`。
- data channel 使用 `SkydiveRTC.dll` 的 `skydive_rtc_send_v2` 与接收回调；协议消息事件名（字符串常量）：

```text
computer.commands
computer.command.results
computer.label.updated
computer.safety.started
computer.safety.finished
computer.inspect.started
computer.input.nack
input.text.append
tool.result.submit
telemetry.report
review_cancelled
canvas.list
annotations.clear
task.activate / task.dismiss / task.finish
```

- 消息字段（`Skydive.exe` `.data` 段中的 CodingKeys/字典键）：

```text
client_event_id / batch_seq / reply_sequence / prompt_revision / rpc_attempt
frame_id / command_id / check_id / call_id / label_id / task_id
execution_ms / client_wait_ms / status / code / message / output
button / character / name / text / timestamp / radius
drawing_id / canvas_id / start_degrees / end_degrees
append / fill / stroke / color / width / text_style
reasoning_effort / client_monotonic / symbolic_hotkeys / command_extensions
client_action_freshness / observed_at_ntp_ms / input_video_capture_ntp_ms
```

- 输入文本限制：`Skydive input exceeds the server's 8192-byte limit.` / `Skydive input must contain 1 to 8192 UTF-8 bytes.` / `input.text.append`。
- 用户输入抢占时发送 `computer.input.nack`；用户暂停/取消审查发送 `review_cancelled`。
- 事件分类：`client_closed`、`server_closed`、`protocol_error`、`expired`、`unsupported_event`、`skydive_v1_event`。

【推断】Windows 版与 macOS 共享事件协议和命令/绘画 DSL；data channel 承载 JSON 或二进制编码的事件包（二进制中存在 `skydive_v1_wire_events`、`native_wire_events`、`skydive_v1_event` 与 `protobuf_analytics_events` 字符串，说明存在 v1 wire 事件 schema 与 protobuf 分析上报；具体线上编码未通过抓包验证）。

## 六、交互双工：抢占、steering 与任务

### 6.1 物理输入监控与停止

- 模块/类型：`PhysicalInputMonitorWindows`、`ComposerKeyboardWindows`、`ComposerKeyWindows`、`ComposerDeadKeyWindows`、`AltChord`、`WindowsChord`、`InputDeviceWindows`、`LauncherShortcutWindows`。
- Win32 API：`GetAsyncKeyState`、`GetKeyState`、`GetLastInputInfo`、`SetWindowsHookExW`、`CallNextHookEx`、`UnhookWindowsHookEx`、`RegisterHotKey`、`ToUnicodeEx`、`MapVirtualKeyExW`、`SetWinEventHook`。
- 检测到真实输入时：
  - 释放模型保持的键/鼠标按钮；
  - 发送 `computer.input.nack`；
  - UI 文案：`Blocked or interrupted by user input.`、`Rest of reply skipped. Held: ...`、`The rest of the affected reply was skipped. All held keys, modifiers, and mouse buttons were released.`、`Earlier commands may already have taken effect. Use this picture to decide what to do next. Do not repeat those actions blindly.`、`Skydive could not perform a command. Checking the screen again.`、`Waiting for a fresh picture after user input.`。
- 停止方式：`DoubleEscape`（双 Esc）、Stop 按钮、任务栏/Composer、`stop`/`hangup` 控制消息、`hangup` 图标；`Stopping Skydive`、`Stop Skydive`、`Skydive is ready`。
- 启动快捷键：`launcherShortcut`、`stopShortcut`、`Skydive is ready` / `Registering your shortcut` / `Shortcut worked.` / `... is unavailable. Choose another shortcut.`。
- 启动器输入：`skydive.launcherHistory`、`skydive.launcherInput`、`LauncherPrompt`、`LauncherHistory`、`SessionLaunch`、`SessionLaunchRequest`、`SessionSteering`、`Commands interrupted for launcher steering.`、`InstantTyping`、`ComposerDrag`、`ComposerSpring`。
- 会话抢占：`UserInputInterruption`、`PhysicalInput`、`MouseButtonEvent`、`Observation`、`Boundary`、`CommandState`、`CommandMonitorState`、`SessionRecovery`、`SessionReconnect`、`SessionLifecycleHost`。
- 静音/语音中断：`MicrophoneFeedback`、`MicrophoneDelivery`、`PendingAudioPrompt`、`VoiceRestore`。

### 6.2 任务、检查点与恢复

- 任务相关类型：`SessionTasks`、`LegacySessionTasks`、`TaskCheckpoint`、`PrimaryTaskStore`、`PrimaryTaskArchive`、`ComposerTask`、`PrimaryTaskIntent`、`TaskOrigin`、`TaskInput`、`UserOrigin`、`OutboxKey`、`PrimaryWriter`、`StorePreparation`、`CheckpointBinding`、`BoundStore`。
- 恢复/暂停文案：
  - `This task was automatically paused because the app crashed. Resume this task on user request.`
  - `This task was automatically paused because the user quit the app. Resume this task on user request.`
  - `The saved task is no longer available.`
  - `The task store changed. Open Skydive to resume work.`
  - `Another connection owns the database.`
  - `Another Skydive session is using this account...`
  - `Task preparation failed (error ...)`、`Waiting for the display`、`Verify the selected display before resuming.`
- 任务状态值：`queued`、`active`、`success`、`paused`、`appQuit`、`unexpectedExit`、`Stopped`。
- 任务与记忆：
  - `Reset Skydive's memory`、`Clear Skydive task memory?`、`This permanently deletes shared notes, completed tasks, and session history for this account on this ... . Unfinished tasks, including paused tasks, and items still in use are kept.`
  - `note_files` 表与 `memory.md` / `preferences.md`、`NoteReader`、`TaskNotesWindows`、`TaskNotesPaneWindows`；
  - `skydive.preference.` 键前缀。
- 任务事件：`task.activate`、`task.dismiss`、`task.finish`；`Unrecognized pending task action.`、`This command requires a live engine connection.`。

### 6.3 物理输入与命令规则（Windows 差异）

命令与错误文案显示 Windows 实现遵循同一套行式 DSL，并加入 Windows 专属约束：

- 命令/动作 token（来自 `SessionTimingWindows`/`DesktopCommand` 附近字符串）：

```text
move click drag scroll press hold hotkey text sleep wait stop hangup release
inspect fill rect line platter circle polyline label canvas angle confirm confirm.cancel
canvas.list annotations.clear task.activate task.dismiss task.finish
begin delta ready cancelled
```

- 可直接确认的语法片段：
  - 移动：`move X,Y [SPEED]`、`moveX,Y`；`X,Y` 为有限数，无符号为画面像素绝对坐标，带 `+`/`-` 为相对桌面点的位移；`Use +0 to leave an axis in place.`
  - 滚动：`scrollDY[,DX]`，整数 wheel delta，范围 `-32768..32767`，`DY` 正值向上、`DX` 正值向右；
  - 文本：`CHAR` 需在本地键盘布局中单键可达（含 Shift/AltGr/Option 组合）；`Windows text requires one line. Use a separate enter action only for an intended key press.`；`Windows literal text requires a Unicode packet.`；
  - 键名：使用命名键；Windows 上支持 `ctrl`、`win`，多虚拟桌面；
  - 确认：`confirm MILLISECONDS X,Y`（正时长、绝对画面坐标）；
  - 等待：`sleep` / `sleepMILLISECONDS`、`wait TIMESTAMP`（有限非负单调时钟秒数，上限检查 `The wait timestamp is too large.`）；
  - `release` 无参数，清除所有保持状态；`Start each command on its own line. release takes no arguments and clears all holds.`；`Use release before text when any keys or modifiers are held.`；`Use release before confirm.`
  - 绘制命令可与输入冲突并行处理（`Drawing commands can proceed through any of these conflicts.`）。
- Windows 专属错误/行为：
  - `Windows did not reach the requested pointer position.`
  - `Windows changed the pointer recipient.`
  - `The confined drag changed windows.` / `Windows lost pointer confinement.` / `Windows did not confirm the confined movement.` / `The drag target left the confined window.`
  - `Windows wheel deltas between -32768 and 32767.`
  - `Windows did not deliver the key event.` / `Another key event is pending.`
  - `The user is already holding this key.` / `... is already held. Use release before tapping it.`
  - `Mouse button is already held.` / `Mouse button is not held.`
  - `Windows could not verify keyboard input at this integrity level.` / `Mouse and keyboard control is disabled.`
  - `The desktop pointer is unavailable on the selected display.` / `The pointer is outside the active display. Use an absolute move on the main view first.` / `The pointer changed displays. Wait for a fresh picture.`
  - `Windows currently reserves ...`（保留快捷键/热键提示，见 `0xAC3AC0` 附近文案）
  - `The paused target is no longer available.` / `No task session is available.`
  - `Windows could not insert text.` / `Keyboard focus changed during text entry.`
- 光标速度：`Cursor motion` 文案定义 `deliberate`、`balanced`、`fast` 预设；`move X,Y [SPEED]` 可覆盖速度，显式 SPEED 使用距离/每秒桌面点；Drag 支持 timed move 路径插值，也支持多个 waypoint 形成曲线。
- 绘画/标注：`SkydiveWindow+Drawings`、`DesktopDrawingPresenterWindows`、`DesktopCanvasStore`、`DrawingScene`、`RasterInkViewWindows`、`InkMotion`、`InkPlayback`、`CanvasDocumentWindows`；画布命令 `canvas.list`、`annotations.clear`、`confirm.cancel`；墨迹状态/错误 `No screen is available for ink.`、`Mouse angle requires a local model cursor.`、`Mouse angle must be between -360 and 360 degrees.`。

## 七、账号、权限、安全与用量

### 7.1 引导与权限

【实测/包内】Windows 引导页字符串（`WelcomeWindows`、`StartupSettingsWindows`）：

- 流程步骤：`welcome`、`permissions`、`shortcut`、`account`、`stopping`、`finish`；
- 欢迎：`Welcome to Skydive`、`Control your computer at the speed of thought, just by speaking or typing.`、`Skydive works with Windows`、`Skydive can handle tedious tasks so you don't have to.`；
- 权限/显示：
  - `Allow Screen Recording` / `Screen Recording allowed` / `Screen capture was blocked` / `Allow Screen Recording to see your screen` / `Skydive couldn't verify access to your screen.`
  - `Display settings`、`Check your display connections. If you're duplicating displays, choose Extend or use a single display.`、`Check for app updates.`
  - 屏幕捕获隐私设置 URI：`ms-settings:privacy-graphicscaptureprogrammatic`（`Windows.Graphics.Capture.GraphicsCaptureAccess`）
  - `Open Windows Settings`、`If this setting is managed, contact your administrator.`、`Windows couldn't confirm access. Try again.`
  - 共享字符串中保留 `Allow Accessibility to control your Mac`（Windows 上是否走 UIA/辅助功能授权需动态验证）
- 隐私告知：
  - `Skydive sends a live view of your screen to OpenAI and can click and type across apps. Other windows, messages and notifications may be visible.`
  - `Skydive shares the display under your pointer. It also sends thumbnails of the others and can switch to a full view of any display.`
  - 麦克风：`When your mic is on, Skydive sends audio to OpenAI. This can include conversations nearby.` / `Continue without voice`。
- 账号：
  - `Skydive uses your ChatGPT account to check access.`、`Sign in with ChatGPT`、`Continue in Browser`、`Finish signing in`、`Continue in your browser. This window will update when you finish.`、`Checking your ChatGPT account`、`Couldn't check your account`、`Check your account and workspace in ChatGPT Desktop, then try again.`、`Your ChatGPT account changed`、`This account doesn't have Skydive access`、`Finish signing in to ChatGPT in your browser`、`Sign in to ChatGPT to continue`；
  - 登录调用/错误：`ChatGPT sign-in did not succeed.`、`Skydive couldn't finish signing in. Please try again.`、`Sign-in took too long. Please try again.`、`Could not open the sign-in page.`、`Check your connection and try again.`、`Open Skydive from ChatGPT to use its sign-in helper.`、`features.plugins=false`；
  - 包族/应用身份：`OpenAI.Codex_3k8sg7r9htsxt`、`OpenAI.Codex_2p2nqsd0c76g0`、`OpenAI.CodexBeta_*`、`OpenAI.CodexNightly_*`、`ChatGPT (Nightly).exe`、`ChatGPT (Beta).exe`、`com.openai.skydive.windows`、`com.openai.skydive.onboarding.`。
- 账户/用量接口：
  - `https://chatgpt.com/backend-api/tbo/primary`（附带 `ChatGPT-Account-ID`、`X-OpenAI-Product-Sku`、`OAI-Client-Version`）
  - `https://chatgpt.com/backend-api/wham/usage`（`ChatGPT-Account-ID`、`x-openai-codex-pricing-chooser`）
  - `https://chatgpt.com/settings/usage`
  - `https://chatgpt.com/pricing/credits?audience=workspace`、`https://chatgpt.com/pricing/credits?source=skydive`
  - `https://chatgpt.com/admin/members?tab=requests`
  - 用量/额度类型：`SkydiveUsageLimit`、`SkydiveUsageMonitor`、`UsageHost`、`CreditWarning`、`Admission`、`Denial`、`RateLimit...`；文案 `Using credits`、`Out of usage until ...`、`Free trial limit reached`、`... of your free trial left`、`Free trial limit reached`、`rate_limit_reached_type`、`workspace_owner_credits_depleted`、`workspace_member_credits_depleted`、`sidebar_usage_warnings`。
  - 节假促销：`From now through January 2, you can try Skydive for free for one hour each week.`（`OnboardingPromo`/`Holiday`）。

### 7.2 安全审查与数据脱敏

- 自动安全审查/Guardian：
  - 类型/文案：`GuardianDenial`、`Checking this action for safety`、`Task stopped for safety`、`Action blocked by auto-review`、`Skydive blocked an action.`、`Skydive could not perform a command. Checking the screen again.`、`Skydive blocked...`；
  - `computer.safety.started` / `computer.safety.finished` 事件；
  - `review_cancelled`。
- 网络/策略限制：`Codex network requirements block Skydive`、`Codex didn't return a valid ChatGPT user and workspace.`、`Another Skydive session is using this account...`。
- 遥测/日志脱敏字段列表（`.data` 段中字符串）：

```text
auth authentication authorization cookie setcookie clientsecret secret token
accesstoken refreshtoken apikey password credential credentials bearer
signaling sessionid dotid
```

- 本地分析/上报：
  - `SKYDIVE_LOCAL_ANALYTICS`、`SKYDIVE_ONBOARDING_MILESTONE_`、`SKYDIVE_SESSION_INPUT_MODE_`、`SKYDIVE_ONBOARDING_INPUT_PATH_`、`SKYDIVE_COMPUTER_USE_ACTION_`、`SKYDIVE_WINDOWS_TIMING`；
  - `https://chatgpt.com/ces/v1/rgstr`、`http://127.0.0.1:7009/v1/rgstr`、`https://ab.chatgpt.com`、`X-OpenAI-Authorization`、`OAI-Client-Version`、`application/json`；
  - protobuf 事件名：`SkydiveOnboardingMilestoneObserved`、`SkydiveComputerUseStarted`；
  - Statsig/feature gates：`feature_gates`、`dynamic_configs`、`skydive_holiday_promo`、`statsigEnvironment`、`RolloutLog`、`RolloutFeedbackDelivery`、`WebSocketLog`。
- 反馈：
  - 接口 `https://chatgpt.com/backend-api/conversation/voice/skydive/feedback/complete`，请求头 `ChatGPT-Account-Id`，JSON；
  - 错误文案：`Shorten the feedback note before sending.`、`Couldn't prepare the session diagnostics.`、`Sign in with the account that started this session.`、`Your ChatGPT email changed. Reopen feedback and try again.`、`Couldn't send feedback (HTTP ...)`、`Too many feedback requests. Try again in 15 minutes.`、`Feedback is unavailable for this account or workspace.`、`Sign in with ChatGPT and try again.`、`Sending was canceled.`、`Add a note before sending.`；
  - 评级 `thumbs_up` / `thumbs_down`，字段 `Status` / `Receipt` / `Sender` / `Rating`。

## 八、持久化、录制与诊断

### 8.1 SQLite 数据库与表

【实测/包内】数据库文件名与 SQL schema：

- `skydive.sqlite3`：主任务/历史/归档数据库文件；可见 SQL schema 覆盖以下表与索引：
  - `state`（单例 revision、`last_update_id`、`last_digest`、`writer_epoch`、`next_task_id`、legacy import/receipt 字段）
  - `pending`（`sequence`、`id`、`kind`、`payload`、`accepted`）
  - `tasks`（`id`、`record BLOB`、`wire_bytes`；`wire_bytes+1` 总量限制）
  - `files`（`id`、`owner_task_id`、`revision`、`ciphertext`、`wire_bytes`）
  - `file_task_refs`、`file_task_refs_by_task`、`task_wire_sizes`、`file_wire_sizes`
  - `history_items`（`id`、`kind`、`created`、`expires_at`、`revision`、`record`）
  - `history_blobs`（`id`、`item_id`、`media_type`、`byte_count`、`sealed`；`byte_count` 1..8388608）
  - `file_item_refs`、`history_session`（`singleton`、`number`、`id`、`confirmed`、`activity`、`writer_pid`、`writer_process`）
  - `rtc_reservation`（`singleton`、`id`、`pid`、`encrypted`）
  - 上下文/历史查询涉及的表：`context_windows`、`context_items`、`context_inputs`、`context_input_media`、`history_entries`、`history_sessions`、`history_item_numbers`、`history_typed_requests`、`history_message_chunks`、`video_archive_progress` 等（同一数据库文件归属需动态验证）。
- `activity.sqlite3`：本地活动统计 `activity(local_hour TEXT, metric TEXT, total REAL)`，metric 包括 `millimeters`、`clicks`、`drags`、`scrolls`、`keyPresses`、`characters`、`words`、`activeSeconds`。
- 其他数据库版本错误：`Unsupported primary task database version ...`、`Unsupported account database version ...`、`PRAGMA user_version`。
- SQLite pragmas：`PRAGMA journal_mode=WAL`、`PRAGMA synchronous=FULL`、`PRAGMA foreign_keys=ON`。
- 限制/校验错误：
  - `Skydive tasks and files exceed the 7 MiB bootstrap limit.`
  - `Skydive input must contain 1 to 8192 UTF-8 bytes.`
  - `Skydive input exceeds the server's 8192-byte limit.`
  - `Skydive input receipt did not match its submission.` / `Unexpected Skydive input receipt.`
  - `Expected Skydive command batch ...`
  - `History item exceeds the maximum restore page size.`
  - `Stale or conflicting history item revision.` / `Missing or invalid sealed history attachment.`
  - `History attachments exceed the 32 MiB update limit.`
  - `Cannot download uncited history media.`
  - `Invalid saved history media type.`（媒体类型 `image/jpeg`、`audio/wav`）
  - `Another Skydive app has outstanding requests. Quit that app and try again.`
  - `Duplicate history attachment.` / `Unrequested history attachment.` / `Reference-only history has no citing file.`
  - `task store changed` 等并发写保护错误。
- 【实测/包内】数据保护：
  - 导入 `CryptProtectData` / `CryptUnprotectData`（DPAPI）；
  - `files.ciphertext`、`history_blobs.sealed`、`rtc_reservation.encrypted` 字段；
  - `SQLite/ClientDataKey.swift`、`SQLite/Authorization.swift` 类型；推测对本地敏感记录做 DPAPI 封装，具体密钥派生/作用域需动态验证。
- 录制/诊断路径/文件：
  - 目录字符串：`skydive/logs/drawing`、`skydive-recordings`、`~/Documents/Skydive`（仅 macOS 前端占位）、`recording.mp4`、`tasks.lock`；
  - `DrawingDiagnostics` 限制：`Drawing trace reached its size limit...`、`Drawing screenshots reached their 64 MB limit...`、`Screenshot writer fell behind...`、`Drawing trace could not be saved: ...`；
  - `WebSocketLog` / `SessionLogWindows` / `SessionTimingWindows` / `LaunchMonitorWindows` / `MemorySampleWindows` / `RolloutLog`。
- 诊断/设置读取：
  - `skydive.startupModels`、`skydive.servers.v1`、`skydive.roundRobinEngines`、`skydive.selectedServer`、`skydive.reasoning`、`skydive.showReasoningEffort`、`skydive.cursorSpeed`、`skydive.modelSpeed`、`skydive.defaultReplacesSpeed`、`skydive.replacementSpeed`、`skydive.virtualKeyboardInput`、`skydive.recording`、`skydive.bundledSetupComplete`、`skydive.bundledSetupStep`、`skydive.onboardingStep`、`skydive.launcherHistory`、`skydive.launcherInput`、`skydive.preference.`。

### 8.2 录制与本地媒体

- 录制设置字符串：`Save task recordings`、`Include microphone in recordings`、`Save recordings to`、`Open recordings folder`、`openRecordingsFolder`、`skydive.recording`、`recordingFolder`、`saveVideo`、`saveVoiceAudio`、`Disconnect and finish recording to change recording settings.`、`Recording settings changed while the folder picker was open.`、`Could not write the prompt to Comments for recording part ...`。
- 录制相关类型/错误：`RecordedTaskWindows`、`RecordingFolderWindows`、`RecordingFileWindows`、`RecordingAudioSpoolWindows`、`DesktopRecordingSettings`、`The recording could not keep up with capture.`、`Recording stopped early`、`Couldn't save the recording`、`Could not create a recording file.`、`Invalid recording folder.`、`Publish the recording`、`Locate the saved recording`、`Trim buffered recording audio`、`Seek buffered recording audio`、`Read buffered recording audio`、`Store buffered recording audio`、`Incomplete buffered recording audio.`。
- 录制目录/文件：`skydive-recordings`、`recording.mp4`（`.data` UTF-16 字符串）。
- 音画编码/封装：Media Foundation + D3D11 + `SkydiveRTC.dll`（libwebrtc）共享；具体 MP4 muxer 与编码参数未恢复。

## 九、与 macOS 版本的对照

| 维度 | macOS（`26.1212.32238` 包） | Windows（`26.1215.5372.0` 包） |
| --- | --- | --- |
| 客户端形态 | `Skydive.app` + `SkydiveHelper.app`，Bundle ID `com.openai.sky.dive` | `resources/skydive/Skydive.exe`，应用标识 `com.openai.skydive.windows`，无独立 helper |
| UI 技术 | AppKit/SwiftUI 等原生 macOS 组件 | Swift + WinUI 3 / Windows App SDK XAML 资源 |
| 宿主入口 | `Skydive.app` 安装/LaunchAgent/Unix socket | MSIX `Skydive` Application 入口（`ChatGPT.exe --open-skydive`）、`ExecutionAlias`、命名管道 `\\.\pipe\codex-skydive-*` |
| WebRTC 库 | `LiveKitWebRTC.framework` | `SkydiveRTC.dll`（libwebrtc + Skydive C ABI，25 个导出） |
| 屏幕采集 | ScreenCaptureKit、VideoToolbox、CoreGraphics | Windows Graphics Capture、DXGI Output Duplication、D3D11/D2D1/DComp、Media Foundation |
| 输入注入 | CoreGraphics、IOHID、Accessibility API | `SendInput`、`SetWindowsHookExW`、`GetAsyncKeyState`、`RegisterHotKey`、`ToUnicodeEx`、`SetWinEventHook` |
| 权限引导 | TCC（Accessibility、Screen Recording、Microphone 等） | Windows 隐私设置（Screen Recording / Graphics Capture programmatic）、麦克风、显示设置；共享代码仍保留 macOS TCC 文案 |
| 本地存储 | SQLite + Keychain/文件保护 | SQLite（`skydive.sqlite3`、`activity.sqlite3` 等）+ DPAPI（`CryptProtectData`/`CryptUnprotectData`）+ `ciphertext`/`sealed` 字段 |
| 协议/命令 | WebRTC + 行式 DSL + `computer.*` 事件 | 同一套事件名/命令族/任务与 memory 结构，Windows 特定入口/快捷键/显示规则 |
| 录制/反馈/用量 | 同名接口与功能（反馈 URL、`/backend-api/tbo/primary`） | 同名接口与功能（反馈 URL、`/backend-api/tbo/primary`、`/backend-api/wham/usage`、pricing/usage 页面） |
| 共享源码迹象 | `SkydiveSessions`、`SkydiveEngines`、`SkydiveWindows` 等模块 | 相同模块前缀及 `SkydiveWindows/...Windows.swift`、`SkydiveTransceiver/TransceiverPeerWindows.swift` 等共享/平台分支文件 |

【推断】Windows 与 macOS 版本共享 Swift 会话/任务/命令/引擎契约，平台层分别实现窗口、采集、输入、覆盖层和传输封装；Windows 版额外围绕 MSIX 应用别名、任务栏/Copilot key、命名管道设置和 WinUI 3 做了 Windows 专属集成。

## 十、未决与后续验证

1. **真实运行流程**：未在登录有 Skydive 权限的账号上启动 Windows 客户端；未验证 `launchSkydive` 原生接口的完整参数、`resources/skydive/Skydive.exe` 的实际启动命令行及命名管道握手细节。
2. **网络与 wire 格式**：未抓取 `https+skydive-v1://chatgpt.com/realtime/sd` 的真实信令与 WebRTC 数据通道流量；`SkydiveRTC.dll` 25 个 C ABI 的调用约定、参数结构体和返回值仅从导出名与调用点字符串推断。
3. **数据通道编码**：观察到 `skydive_v1_wire_events`、`native_wire_events`、`skydive_v1_event`、protobuf 分析事件名及大量 JSON/CodingKeys 字段，但未确认 data channel 实际编码（JSON 文本、二进制帧或 protobuf）和事件批次格式。
4. **本地数据库位置/权限**：观察到 `skydive.sqlite3`、`activity.sqlite3` 文件名、DPAPI API 与加密列，但未定位 Windows 数据目录路径、ACL、DPAPI scope 与多账户隔离细节。
5. **WGC/DXGI 切换策略**：导入同时包含 Windows.Graphics.Capture 与 DXGI Output Duplication；未确认不同 Windows 版本/多显示器场景下的选择与回退条件。
6. **媒体参数**：视频编码器（H.264/VP8/VP9/AV1 之一）、分辨率/帧率/码率、音频采样率/声道/Opus 参数未从实际运行或完整反汇编恢复。
7. **安全内容未完全覆盖**：Skydive 隐私声明、自动化安全审查（Guardian/auto-review）触发条件、账户/工作区限制与区域/套餐开关未动态验证；部分字符串为共享代码编译进 Windows 二进制的 macOS 文案。
8. **`resources/skydive/` 之外的依赖**：MSIX 中另存在 `codex-windows-sandbox-service.exe`、`codex-code-mode-host.exe`、native `.node` 模块等；与 Skydive 的直接关系仅确认宿主主进程 bundle 对 `Skydive.exe`/`launchSkydive` 的引用。

## 十一、复现分析步骤

```bash
APP="/c/Program Files/WindowsApps/OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0/app"

# 文件规模与哈希
find "$APP/resources/skydive" -type f | wc -l
sha256sum "$APP/resources/skydive/Skydive.exe" "$APP/resources/skydive/SkydiveRTC.dll"

# PE 节/导入/导出
python - <<'PY'
import sys
sys.path.insert(0, 'tools/re')
from pe import PE
pe = PE(r'C:\Program Files\WindowsApps\OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0\app\resources\skydive\Skydive.exe')
print([(s['name'], hex(s['vsize'])) for s in pe.sections])
dlls = sorted({dll for _, dll, _ in pe.imports()})
print(len(dlls), dlls)
PY

# 关键字符串与 RVA
python - <<'PY'
from pathlib import Path
d = Path(r'C:\Program Files\WindowsApps\OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0\app\resources\skydive\Skydive.exe').read_bytes()
for s in [b'Usage: Skydive.exe --standalone', b'https+skydive-v1://chatgpt.com/realtime/sd',
          b'computer.commands', b'skydive.sqlite3']:
    print(s, hex(d.find(s)))
PY

# 宿主集成
# 解包 app.asar / webview.asar 后搜索：
#   --open-skydive / openNativeCompanion / launchSkydive
#   codex-skydive- / SKYDIVE_SETTINGS_SOCKET / agent-ready
#   skydive / native-companion
```

## 十二、对 luna-cua 的参考边界

1. **宿主与 agent 分层**：Windows Skydive 将任务/会话/状态管理放在 Swift 应用进程，将实时媒体/加密传输隔离到 `SkydiveRTC.dll`，宿主 ChatGPT 只负责启动与设置管道；与 luna-cua 的“SDK 宿主 + 原生 helper”分层可对照。
2. **设置与运行分离**：宿主通过带随机 token 的命名管道读取 Skydive 的设置 schema（toggle/choice/slider/text/action/info/shortcut），并将 UI 状态/设置刷新序列化；可直接借鉴其“设置 schema 由原生组件提供、宿主渲染”的边界。
3. **命令 DSL 与安全状态机**：Windows 版的 Windows 专属约束（坐标语义、wheel delta 范围、文本单行/Unicode 包、按键保持与 `release`、输入完整性校验、劫持/抢占 NACK）补齐了 macOS 报告中的行为规格。
4. **本地加密与容错**：SQLite WAL/FULL + DPAPI/ciphertext/sealed、任务 checkpoint/outbox、崩溃自动暂停、7 MiB bootstrap/32 MiB 附件限制与历史 revision 校验，可作为 luna-cua 会话持久化与恢复设计的参考。
5. **迁移限制**：Skydive 的实时音视频双工与专用模型/后端强耦合；luna-cua 应复用的重点是协议状态机、抢占/不盲目重放、任务持久化和安全审查边界，而非直接移植其媒体管线。
