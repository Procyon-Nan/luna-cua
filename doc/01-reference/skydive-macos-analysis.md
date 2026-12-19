# Skydive macOS 客户端分析报告

Windows 对应实现见 [skydive-windows-analysis.md](skydive-windows-analysis.md)（Codex App `26.1215.5372.0`）。

调查日期：2026-12-16  
分析对象：ChatGPT macOS 客户端 `26.1212.32238` 内置的 `Skydive.app`  
分析方式：官方文档 + 官方 CDN 分发包静态分析 + 第三方公开分析交叉核对  
证据边界：未在 macOS 26 上动态运行，未抓取真实信令和 WebRTC 流量。

## 证据标记

本文用以下标记区分结论来源：

- **【实测/包内】**：直接来自官方分发包的文件、元数据、二进制字符串或 SQL schema。
- **【推断】**：由包内证据组合得出的架构判断。
- **【官方】**：来自 OpenAI 官方发布文章、Help Center 或 GPT-6.1 Terra System Card。
- **【第三方】**：仅见于网络公开分析或开源复现项目，未能在本机分发包中直接复核。

## 一、结论摘要

Skydive 是 OpenAI 内置于 ChatGPT macOS 桌面应用的实时 computer use 原生应用，内部工程名包含 `Hyperdrive` / `Dive`。它独立于 `@oai/sky`，与 Codex Computer Use 分属两套组件。

核心特征：

- 单条持久 WebRTC 连接同时承载上行屏幕视频、上行音频、下行模型语音和双向 SCTP data channel。
- 本机持续上传屏幕画面和 48 kHz 立体声 Opus 音频，模型持续回传语音，并通过 data channel 下发命令批次。
- 命令采用行式文本 DSL，客户端在本机用 ScreenCaptureKit、VideoToolbox、CoreGraphics、IOHID、Accessibility API 等原生接口执行。
- 用户可在模型工作期间通过语音、文字、鼠标或键盘随时抢占；客户端释放输入、取消后续命令、跳过受影响回复，并通知模型基于新画面重新判断。
- 客户端维护任务、历史、记忆、笔记、录制、覆盖层、标注、安全审查和权限引导。
- 产品与 GPT-6.1 Terra、OpenAI 后端实时推理服务、WebRTC 信令和训练/对齐体系高度绑定。

## 二、分析对象与样本

### 2.1 安装包

- 官方 CDN 地址：`https://persistent.oaistatic.com/codex-app-prod/ChatGPT-darwin-arm64-26.1212.32238.zip`
- 大小：`718,810,635` 字节
- SHA-256：`54780ce75b1cd2ed86891b67bcb59ca0351122580beea4dc45ab193c3c5fd6c8`
- 校验结果：本地下载后 SHA-256 与 Homebrew Cask 记录一致。
- Intel 版本：`https://persistent.oaistatic.com/codex-app-prod/ChatGPT-darwin-x64-26.1212.32238.zip`，大小 `746,394,090` 字节，SHA-256 `b65cf13fe48e5b93b9dd7ec3a7378e5b01be3bb672033ed0680bf245e09dbead`。
- Homebrew Cask `chatgpt` 记录版本 `26.1212.32238`，与 Windows 侧 `@oai/sky` 内置插件版本 `26.1212.32238` 同期。

### 2.2 Skydive.app

| 项目 | 值 |
| --- | --- |
| Bundle ID | `com.openai.sky.dive` |
| 显示名 | Skydive |
| 版本 | `26.1214.1002552` |
| Build | `1002552` |
| 最低系统 | macOS 26.0 |
| Commit SHA | `9e02b9abfd07fe04508ab8e1376fb203496cfede` |
| 主程序 | `Contents/MacOS/Skydive`，18,304,080 字节，arm64 Mach-O |
| 工程名 | provisioning profile AppIDName 为 `Dive`；`Resources/Hyperdrive.app` 是指向 `Skydive.app` 的符号链接 |
| 签名团队 | OpenAI OpCo, LLC (`2DC432GLL2`)，Developer ID Application |
| 沙箱 | 未启用 App Sandbox |
| Entitlements | `application-groups`、`keychain-access-groups`、`com.apple.developer.team-identifier` |
| 权限说明 | `NSMicrophoneUsageDescription`、`NSScreenCaptureUsageDescription` |
| 扩展启动标记 | `SkydiveSupportsBackgroundLaunch`、`SkydiveSupportsHostReturn`、`SkydiveSupportsSettingsHelper`、`SkydiveSupportsWorkspaceLaunch` |

### 2.3 包内其他 Skydive 组件

- `SkydiveHelper.app`
  - Bundle ID `com.openai.sky.dive.agent`，LSUIElement。
  - LaunchAgent plist：`Contents/Library/LaunchAgents/SkydiveHelper.plist`
  - Label 与 Mach service：`com.openai.sky.dive.agent`
  - `RunAtLoad=true`，`KeepAlive.SuccessfulExit=false`
  - 主程序 `SkydiveHelper` 255,040 字节。
- `LiveKitWebRTC.framework`
  - 版本目录内动态库 12,366,912 字节。
  - 仅作为 libwebrtc 构建使用；未发现 LiveKit 房间 URL 或 JWT。
- `Package_SkyPermissions.bundle`：系统权限引导覆盖层资源。
- `Skydive_Skydive.bundle`：图标、Dock artwork、Metal shader、语音提示音、引导视频和图片。
- `Contents/embedded.provisionprofile`：AppIDName `Dive`，TeamName `OpenAI OpCo, LLC`，无 ProvisionedDevices。

### 2.4 同一 ChatGPT.app 内的关联组件

- `@oai/sky@0.8.6`、`@oai/cua@0.2.9`、`@oai/cua-repl@0.1.8`、`@oai/browser-desktop@0.1.1`。
- `Codex Computer Use.app`：Bundle ID `com.openai.sky.CUAService`，版本 `26.1214.1002552`，最低 macOS 14.4，包含 `SkyComputerUseService` 和 `CUALockScreenGuardian.app`。它与 Skydive.app 是两个独立组件。
- `cua_node` 运行时：manifest 记录 `platform=darwin`、`arch=arm64`、Node.js `24.24.0-cua.1`。
- `ChatGPT.app/Contents/Resources/app.asar` 与 `webview.asar` 包含桌面宿主代码和界面资源。

## 三、ChatGPT 宿主集成

【实测/包内】`app.asar` 的 macOS 主进程代码包含完整的 Skydive 控制器：

- 功能开关：`codex-app-skydive`。
- 运行条件：macOS 26、已打包应用、功能开关开启、满足内置网络/账号条件。
- 内置资源提取：从 ChatGPT.app 内置目录提取并安装 Skydive.app；第三方文档记录安装位置为 `<codexHome>/skydive/Skydive.app`，本机仅复核了 `codex-app-skydive` 开关、签名校验和通信句柄。
- 代码签名验证：
  - 使用 `codesign` 校验 cdhash。
  - 要求 `anchor apple generic`、bundle identifier `com.openai.sky.dive`、Team ID `2DC432GLL2`。
- 通过 Unix domain socket 与 Skydive 通信：
  - 路径位于 `/tmp/codex-skydive-XXXXXX/settings.sock`。
  - 环境变量：`SKYDIVE_HELPER`、`SKYDIVE_SETTINGS_SOCKET`、`SKYDIVE_SETTINGS_TOKEN`、`SKYDIVE_BACKGROUND_LAUNCH`。
  - 协议为行分隔 JSON，带 32 字节十六进制 token 校验。
  - Skydive → ChatGPT 的状态/事件包括：`agent-ready <build>`、`open-composer`、`open-settings`、`remove-mini-shortcut <key>`，以及带 `sequence`、`visible`、`working`、`returning`、`settingsReady`、`canReopen`、`sections` 等字段的状态。
  - ChatGPT → Skydive 的控制包括：`{sequence, refresh, id, value}`、`{sequence: 0, stop: true, anchor}`。
  - 设置项通过 `sections` 下发，字段类型包含 `toggle`、`choice`、`slider`、`text`、`action`、`info`、`shortcut` 等；Skydive 会把其中名为 `Open Hyperdrive` 的项重命名为 `Open Skydive`。
- 生命周期：
  - 支持后台启动（`SKYDIVE_BACKGROUND_LAUNCH`）和随 ChatGPT 启动。
  - 支持更新时 handoff、退出后返回 `codex://settings/native-companion`。
  - 退出后可由 helper 保留快捷键，直到用户在 ChatGPT 设置中修改或清除。
- 插件/菜单入口字符串：`Open Skydive`、`Stop Skydive`、`Skydive settings`、`Skydive composer`、`Show Skydive`、`Couldn't open Skydive`。

【实测/包内】`SkydiveHelper` 负责：

- 后台/登录启动和 Mach service `com.openai.sky.dive.agent`。
- 全局快捷键注册、冲突检测和借用系统快捷键。
- 代码中出现的相关标识：`KeyboardShortcuts_toggleLauncher`、`raycastGlobalHotkey`、`com.raycast.macos`、`borrowedSpotlightShortcut`、`borrowedPreviousInputSourceShortcut`、`skydive.borrowedSpotlightShortcut`、`skydive.borrowedPreviousInputSourceShortcut`、`claude_desktop_config.json`。
- 对连接方做代码签名要求校验，出现本机 Team ID 和 bundle 标识。

## 四、账号、权限与用量

### 4.1 身份与访问

【实测/包内】相关组件：

- `CodexCLIExecutableLocator`、`CodexAppServerIdentityConnection`、`CodexAppServerIdentityLineReader`、`CodexChatGPTIdentity`、`CodexChatGPTIdentityProvider`、`ChatGPTLoginSession`、`ChatGPTCredentials`。
- 字符串：`CODEX_CLI_PATH`、`CODEX_HOME`、`codex app-server`、`codex app-server exited before returning auth status`、`codex app-server returned an invalid response`、`Codex is using an API key`。
- 访问检查 URL：
  - `https://api.openai.com/auth`
  - `https://api.openai.com/profile`
  - `https://chatgpt.com/backend-api/tbo/primary`
  - `https://chatgpt.com/backend-api/wham/usage`
- 错误与状态：
  - `An error occurred during fetching values for the user. 401`
  - `An error occurred during fetching values for the user. 403`
  - `Your ChatGPT account does not have Skydive access yet.`
  - `Another Skydive session is using this account`
  - `Your ChatGPT account changed. Start a new Skydive connection.`
  - `Codex network requirements block Skydive`
- Statsig 功能开关：
  - `https://ab.chatgpt.com`
  - `https://chatgpt.com/ces/v1/rgstr`
  - `http://127.0.0.1:7009/v1/rgstr`
  - 本地实验键包括 `skydive-instant-typing`、`skydive-onboarding`、`skydive-session-end-reconnect`、`skydive-recordings`。

【推断】`/backend-api/tbo/primary` 用于解析/选择实时引擎配置，对应代码类型 `EnginePolicy`、`AssignedEngine`、`EngineConfiguration`、`EngineCredentials`、`EngineScheme`、`EngineConnection`、`EngineSelection` 和遥测字段 `engine_id`、`engine_selection_ms`。URL 语义来自包内名称和第三方分析，具体 JSON 响应字段未在本机复核。

### 4.2 用量与反馈

- 用量接口：`https://chatgpt.com/backend-api/wham/usage`。
- 价格/额度链接：`https://chatgpt.com/pricing/credits?source=skydive`、`https://chatgpt.com/settings/usage`、`https://chatgpt.com/admin/members?tab=requests`。
- 用量状态文案：`Using credits`、`CreditWarning`、`Out of usage`、`Dismiss usage notice`、`SKYDIVE_SESSION_MILESTONE_USAGE_PAUSED`、`SKYDIVE_SESSION_MILESTONE_USAGE_CONTINUED`、`SKYDIVE_SESSION_MILESTONE_USAGE_UPSELL_CLICKED`。
- 反馈接口：`https://chatgpt.com/backend-api/conversation/voice/skydive/feedback/complete`。
- 反馈声明：`Diagnostics about this session are shared with OpenAI. No video or audio is attached to the feedback.`
- 官方 Help Center：视频和音频数据不保留、不用于训练；后台监听时间计入额度；按秒计费，Default 档 50 credits/分钟，Fastest 为 Pro 500 专属。

### 4.3 系统权限

- TCC 服务标识：`kTCCServiceAccessibility`、`kTCCServiceAccessibilityPerTarget`、`kTCCServiceScreenCapture`、麦克风音频输入。
- `SkyPermissions` 模块提供自动定位系统设置面板和引导覆盖层：
  - Accessibility
  - Screen Recording / Screen & System Audio Recording
  - Microphone
  - Full Disk Access 和文件夹选择器
  - `Device Control and Data Access`
- 权限失败文案：
  - `Allow Screen Recording to see your screen`
  - `Allow Accessibility to control your Mac`
  - `Allow microphone access to use voice`
  - `macOS is blocking keyboard and mouse events. Allow Skydive in System Settings > Privacy & Security > Accessibility, then reconnect.`
- 偏好设置：`skydive.pendingScreenPermissionRestart`、启动参数 `--skydive-after-tcc-restart`，用于授予屏幕权限后自动重启。

## 五、双工通信架构

Skydive 的“双工”包含传输、媒体、控制协议和用户交互四层，四层同时在一条会话内运行。

### 5.1 传输层：单 WebRTC PeerConnection

【实测/包内】关键标识：

- 信令地址：`https+skydive-v1://chatgpt.com/realtime/sd`
- 请求头：`X-Skydive-Preview`
- 协议标识：`Skydive/1.0 (macOS) SkydiveEvents/1`
- 预留流程：`Skydive WebRTC reservation v1`、`ReservedOffer`、`Used the reserved WebRTC answer.`、`Reserved WebRTC channel did not open. Trying a regular offer.`
- 协商要求：`Cannot negotiate Opus and H.264.`
- WebRTC 字段试验串：`WebRTC-ForceDtls13`、`WebRTC-Sctp-Snap`、`WebRTC-IceHandshakeDtls`、`WebRTC-ProbingScreenshareBwe`、`WebRTC-Pacer-PadInSilence`
- 错误与超时：
  - `Cannot create a WebRTC peer connection.`
  - `Cannot add WebRTC media tracks.`
  - `Cannot create the Transceiver data channel.`
  - `Timed out gathering WebRTC candidates.`
  - `Timed out opening the Transceiver data channel.`
  - `Timed out waiting for Skydive session.created.`
  - `Skydive disconnected during the WebRTC handshake.`
  - `Skydive session.created did not match the WebRTC answer.`
  - `Invalid WebRTC answer.`
  - `Transceiver rejected the WebRTC offer (HTTP ...)`
  - `Transceiver refused the WebRTC reservation (STUN ...)`
- 重连与恢复：
  - 重连原因枚举与类型：`RUN_RECONNECT`、`SESSION_RESUME`、`CREDENTIAL_REFRESH`
  - 结果统计：`CONNECTED`、`FAILED`、`CANCELLED`
  - 文案：`Reconnecting in ... (Escape cancels).`、`Reconnect cancelled`、`Reconnect waiting for the launcher`
  - 特性：`skydive-session-end-reconnect`

【推断】连接建立顺序为：

1. ChatGPT 身份/访问/用量检查并通过 `/backend-api/tbo/primary` 获取实时引擎配置。
2. 创建 PeerConnection、上行音视频轨、下行音频接收路径和 SCTP data channel，收集 ICE candidates，生成 SDP offer（上限 10 MiB）。
3. 通过 `chatgpt.com/realtime/sd` 完成 WebRTC reservation 或普通 offer/answer 交换；预留通道打不开时回退普通 offer。
4. ICE/DTLS/SCTP 建立后，data channel 发送/接收 `session.created`，并与 WebRTC answer 做一致性校验；bootstrap session 上限 8 MiB。
5. 进入 ready 状态后开始连续媒体流和事件流；遥测记录 `offer_to_data_channel_open_ms`、`data_channel_open_to_session_created_ms`、`offer_to_ready_ms`、`capture_to_first_accepted_token_ms`。

### 5.2 媒体上行：屏幕视频

【实测/包内】流水线与类型：

- 捕获：`ScreenCaptureKit`、`SCStream`、`SCStreamConfiguration`、`SCScreenshotManager`、`LocalDisplayCapture`、`MultiDisplayComposition`、`MultiDisplayLayout`、`PaddedScreenCapture`、`ScreenArea`、`DisplayThumbnailSource`、`FrameDisplay`。
- 设置：`skydive.displayFrameRate`、`skydive.includeSkydiveUI`、`skydive.compositeVideoCursor`、`skydive.singleDisplay`、`skydive.displayUUID`。
- 编码：`VideoToolbox`、`VTCompressionSession`、`H264AnnexBSamples`、`_AVVideoCodecTypeH264`、`_AVVideoCodecTypeHEVC`、`_CMVideoFormatDescriptionCreateFromH264ParameterSets`、`_CMVideoFormatDescriptionGetHEVCParameterSetAtIndex`、`_kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder`、`_kVTVideoEncoderSpecification_EnableLowLatencyRateControl`。
- 喂入 WebRTC：`ExternalScreenEncoder`、`ExternalScreenEncoderFactory`、`ExternalScreenFrame`、`ScreenVideoEncoder`、`ScreenFrameRenderer`、`FrameMetadata`。
- 帧屏障与过期控制：`SkydiveFrameSubmissionFence`、`DisplayFrameFence`、`frameSubmissionFence`、`retiredPictureNTP`、`latestCapture`、`captureAfter`、`StaleDisplayInput`、`HeldDisplayCrossing`。
- 关键帧等待：`Waiting for a sent keyframe.`、`Sent frame has no compressed sample.`、`Could not render the sent screenshot.`
- 显示器切换：`Switching the capture display requires local video.`、`Switched displays on the current video track.`、`There is no compatible local video stream to switch.`

【推断】桌面帧带采集时间、显示器和 frame 标识，通过提交 fence 与模型命令关联；模型动作执行结果、标注和最新画面之间用时间戳和帧序号保持因果对应，避免对过期画面执行点击。

### 5.3 媒体上行：音频

【实测/包内】

- 输入格式硬要求：`Skydive audio requires 48 kHz stereo PCM.`
- 捕获：麦克风（CoreAudio/AVAudio）和系统音频（ScreenCaptureKit 音频捕获）。
- 混音/编码类型：`ScreenAudioMixer`、`ScreenAudioEncoder`、`ScreenAudioEncoding`、`DirectAudioDevice`。
- Opus 错误：`Cannot create the Opus audio encoder.`、`Cannot finish Opus audio.`、`Opus audio encoding failed.`、`Opus encoder did not describe its packets.`、`Invalid Opus packet size.`
- 设置：`skydive.audioSampleRate`、`skydive.opusPacketMilliseconds`、`skydive.audioWindowSeconds`、`skydive.sendSystemAudio`、`skydive.saveSystemAudio`、`skydive.microphoneVolume`、`skydive.systemAudioVolume`、`skydive.nativeMic`、`skydive.nativeMicShortcut`。
- 语音保活/提示音：`DeadAir.m4a`、`VoiceSounds/start.caf`、`VoiceSounds/end.caf`、`ComposerVoiceSounds`。
- 音频播放：`DesktopModelAudio`、`modelAudio`、`bufferedModelAudio`、Mute/Unmute Remote Playback。

【推断】`DeadAir.m4a` 用于维持后台音频流/会话活跃；语音起止提示音通过 `SystemSoftware.SystemSound` 注册（来自资源目录 `PROVENANCE.md` 记录）。

### 5.4 媒体下行：模型语音

【实测/包内】

- `DesktopModelAudio`、`modelAudio`、`bufferedModelAudio`、`reservedModelAudioStart`、`PendingPCM`、`TransceiverAudioSpan`、`TransceiverAudioSubmission`。
- 模型语音通过 WebRTC 下行音频轨进入本机播放路径，与上行视频和麦克风并行。
- 相关失败/状态：`The model has not consumed its audio for too long. Reconnect to continue.`、`TC has not consumed 30 seconds of microphone audio. Reconnect to continue.`、`The model has fallen too far behind the video. Disconnect and reconnect.`、`Remote video exceeded the model queue.`

### 5.5 Data channel 协议

【实测/包内】

- 事件标识：`skydive_v1_event`
- 格式：JSON，协议名 `Skydive/1.0 (macOS) SkydiveEvents/1`
- 单事件上限：`Skydive event exceeds 65,536 bytes.`
- 历史事件上限：`Skydive history event exceeds 64 KiB.`
- 非法事件：`Skydive event does not match the v1 protocol.`、`Skydive event contains invalid JSON.`
- 事件类型枚举：`transceiver_event_mode`、`transceiver_event_coverage`、`skydive_v1_wire_events`、`native_wire_events`

已确认的事件名：

| 事件 | 用途 |
| --- | --- |
| `session.created` | 会话创建握手，与 WebRTC answer 交叉校验 |
| `session.state_snapshot` | 会话状态快照 |
| `session.history` | 历史同步 |
| `state_checkpoint` | 状态检查点 |
| `computer.commands` | 模型 → 客户端命令批次 |
| `computer.command.results` | 客户端 → 模型命令执行结果 |
| `computer.label.updated` | 标注/标签更新 |
| `computer.safety.started` | 安全审查开始 |
| `computer.safety.finished` | 安全审查完成 |
| `computer.inspect.started` | 检查/观察状态 |
| `computer.input.nack` | 用户输入抢占/拒绝模型输入 |
| `inspection_pending` | 检查进行中 |
| `input.text.append` | 文本输入追加 |
| `tool.result.submit` | 工具结果提交 |
| `telemetry.report` | 遥测上报 |
| `annotations.clear` | 清除标注 |
| `confirm.cancel` | 取消确认 |
| `canvas.list` | 画布列表 |
| `task.activate` / `task.dismiss` / `task.finish` | 任务激活/关闭/完成 |
| `memory.history.request` / `memory.history.page` | 历史分页请求/返回 |
| `memory.attachment.request` / `memory.attachment.unavailable` / `memory.attachment.chunk` | 附件分片传输 |

已确认的协议字段（节选）：

- 标识/顺序：`client_event_id`、`command_id`、`batch_seq`、`reply_sequence`、`call_id`、`label_id`、`check_id`、`submission_id`、`submission_ids`
- 状态/一致性：`state_revision`、`base_revision`、`origin_revision`、`prompt_revision`、`revision_conflict`、`task_state_conflict`、`state_resync_required`
- 结果：`outcome`、`explanation`、`message`、`delivery`、`command_type`、`metrics`
- 任务：`task_id`、`owner_task_id`、`referenced_task_ids`、`deferred_tasks`、`upsert_tasks`、`delete_task_ids`、`next_task_id`
- 历史附件：`transfer_id`、`attachment_id`、`chunk_index`、`chunk_count`、`media_type`、`byte_count`、`origin_revision`
- 帧/延迟：`frame_id`、`observed_at_ntp_ms`、`input_video_capture_ntp_ms`、`client_monotonic`

已确认的限制：

- 任务快照：7 MiB
- bootstrap session：8 MiB
- WebRTC offer：10 MiB
- application context：32,768 字节
- 输入文本：1–8192 UTF-8 字节（`Skydive input must contain 1 to 8192 UTF-8 bytes.`）
- 画布：最多 32 个（`Canvas list exceeds 32 entries.`）
- 历史事件：64 KiB

### 5.6 状态同步、可靠性与重连

【实测/包内】

- 服务端任务管理：`Skydive v1 manages tasks on the server.`，同时支持 `This connection uses legacy tasks.`。
- 状态快照/检查点/历史/记忆分片；
- 幂等提交：`A task submission requires a submission ID.`、`A task submission requires one message and a task state revision.`
- 历史写入 fencing：`history_unavailable`、`history_already_started`、`history_writer_fenced`、`history_checkpoint_failed`、`history_store_unavailable`
- 恢复校验：
  - `Skydive did not restore the requested task state revision.`
  - `Skydive did not restore the requested history session.`
  - `A Skydive history checkpoint requires a resumed session.`
  - `Unsupported field in session.history.`
  - `Unsupported field in session.state_snapshot.`
- 应用退出/崩溃后的任务恢复：
  - `This task was automatically paused because the app crashed. Resume this task on user request.`
  - `This task was automatically paused because the user quit the app. Resume this task on user request.`
  - `dismiss` / `resume`
- 本地持久化临时意图与提交：SQL 中出现 `pending` 表、`kind='intent'`、`kind='submission'`、`last_receipt_id`、`last_receipt_revision`、`writer_epoch`、`writer_pid`、`writer_process`。

### 5.7 流量背压与错误处理

【实测/包内】

- 队列保护：`Too many queued Transceiver replies.`、`Skydive desktop queue full.`、`Skydive storage queue full.`、`Too many pending Skydive archive reads.`
- 媒体消费过慢：模型超过 30 秒未消费麦克风音频、视频队列超出模型队列时，要求断线重连。
- 错误状态枚举：`invalid_json`、`invalid_event`、`protocol_error`、`client_closed`、`server_closed`、`expired`、`unsupported_event`、`dropped_log_event.count`。
- 重连支持凭据刷新、会话恢复和普通重建，Escape 可取消重连。

### 5.8 帧级时钟与遥测

【实测/包内】遥测字段覆盖端到端延迟链路：

- 建连阶段：`offer_to_ready_ms`、`offer_to_data_channel_open_ms`、`data_channel_open_to_session_created_ms`、`initialization_ms`、`engine_selection_ms`
- 采集/提交：`capture_to_first_accepted_token_ms`、`prompt_send_to_first_accepted_token_ms`、`video_queue_to_send_ms`、`input_video_queued_ts`、`input_frame_received_ts`、`input_frame_enqueued_ts`、`input_frame_injected_ts`、`frame_completed_ts`
- 模型/解码：`engine_request_start_ts`、`engine_first_token_received_ts`、`first_token_timestamp_us`、`time_to_decode_ms`、`decode_ms`、`ttft_ms`、`tbt_ms`、`polling_for_input_frame_ms`、`n_input_embeddings`、`frame_token_totals`
- 显示/动作：`display_to_reply_ms_sum`、`display_to_reply_sample_count`、`frame_submission_to_reply_ms_sum`、`received_to_completed_ms`、`injected_to_completed_ms`、`wait_to_inject_ms`、`input_prepare_ms`、`send_to_first_token_ms`、`direct_input_free_ms_max`
- 网络/WebRTC：`network_round_trip_sample_count`、`network_round_trip_ms_sum`、`webrtc_frame_timestamp_ns`、`estimated_video_capture_ntp_ms`、`capture_ntp_estimate_basis`、`client_wall_clock_and_webrtc_frame_time`、`source_capture_time_us`
- 交互：`bidi_listening_ms`、`bidi_voice_ms`、`bidi_voice_invocation_count`、`bidi_listening_start_count`、`bidi_user_stop_count`、`bidi_error_count`、`bidi_server_close_count`、`native_microphone_ms`、`native_microphone_invocation_count`、`escape_interruption_count`、`steering_interruption_count`
- 会话提示上下文片段：`Date: {date}`、`Time: {time}`、`Monotonic time: {monotonic_s}`、`Frame time: {frame_time}`、`Round-trip time: {rtt_s}`、`Held modifiers: {modifiers}`、`Confirmed commands: {recent_commands}`

## 六、交互双工：抢占、steering 与任务并发

### 6.1 语音与文本双工

- 官方 Help Center：Skydive 可以在用户说完之前开始工作；后台监听也计入额度。
- 两类语音统计并存：`bidi_*` 与 `native_microphone_*`，界面文案包含 `Listening`、`Voice paused`、`Microphone muted`、`Unmute microphone`、`Cancel voice connection`、`Voice requires a connection.`。
- 文本输入：`input.text.append`、`submission_id`、`pendingSubmission`、`inFlightSubmission`、`PendingAudioPrompt`。
- 文本/语音模式切换、composer 浮层、launcher 面板和全局快捷键由 `SkydiveShortcutAgent`、`SkydiveShortcutClient`、`SkydiveSupport` 等模块承载。

### 6.2 物理输入抢占

- 模块：`PhysicalInputMonitor`、`VirtualInputRouter`、`VirtualInput`、`SecureInputFocus`、`EventTap`、`SyntheticEvent`、`SystemEvent`。
- 检测到真实鼠标/键盘输入后：
  - 跳过当前剩余模型回复；
  - 释放模型按住的键、修饰键和鼠标按钮；
  - 发送 `computer.input.nack`；
  - UI/提示：`Blocked or interrupted by user input.`、`The rest of the affected reply was skipped. All held keys, modifiers, and mouse buttons were released.`、`Earlier commands may already have taken effect. Use this picture to decide what to do next. Do not repeat those actions blindly.`
- 三类安静期设置：Pointer / Keyboard / Click Quiet Period。
- 停止方式：两次 Escape、`Command Shift Period`、Stop 按钮、菜单、Dock、hangup。
- steering：
  - `SessionSteering`、`steeringRevision`、`steeringRequest`、`pendingInput`、`pendingReview`、`UserInputInterruption`
  - `Commands interrupted for launcher steering.`
  - `releaseInputForComposerPause()`
- 暂停状态：`Drawing paused. Ink is preserved. Restart tools with absolute coordinates.`、`Ink interrupted. Start a new stroke with absolute coordinates.`、`The paused click target is no longer available.`

### 6.3 任务队列与并发

- 任务指令片段：`Work on the queued tasks in priority order. Activate a task to work on it, or stop it if no work remains.`
- 事件：`task.activate`、`task.dismiss`、`task.finish`
- 崩溃/退出后自动暂停任务，用户可 resume 或 dismiss。
- 同账号单会话保护：`Another Skydive session is using this account`。

## 七、本机执行层

### 7.1 命令 DSL

【实测/包内】命令按行解析，错误文案构成完整的行为规范。可确认的命令族与语法示例：

- 指针：`move X,Y [SPEED]`、`moveX,Y`、相对移动 `+/-`
- 鼠标：点击、左/中/右键、拖拽、按下/释放、`release`（无参数清空所有按住状态）
- 滚动：`scrollDY` 或 `scrollDY,DX`，整数像素
- 键盘/文本：`press`、`type`、`text`、`hotkey`、`release`；按住的键/修饰键/鼠标需先 release
- 等待：`sleep`、`sleepMILLISECONDS`、`wait TIMESTAMP`、`confirm MILLISECONDS X,Y`、`confirm.cancel`、`confirm cancel`
- 检查/任务：`inspect`、`clear`、`canvas`、`canvas.list`、`task.activate`、`task.dismiss`、`task.finish`、`hangup`
- 标注/绘图 DSL：
  - `line X1,Y1,X2,Y2 [COLOR] [stroke COLOR] [width N] [id NAME]`
  - `circle CX,CY,R [COLOR] [fill COLOR] [stroke COLOR] [width N] [id NAME]`
  - `arc CX,CY,R,START,END [COLOR] [stroke COLOR] [width N] [id NAME]`
  - `polyline X1,Y1 X2,Y2 ... [COLOR] [stroke COLOR] [width N] [id NAME]`
  - `platter X1,Y1,X2,Y2 [tint COLOR] [radius N] [id NAME]`
  - `label X,Y [COLOR] [style STYLE | size N] [font "NAME"] [emphasized] [id NAME] : TEXT`
  - `text1 [COLOR] [SIZE] X,Y:TEXT`
  - `bg on [COLOR]` / `bg off` / `bg move [@SPEED] X,Y` / `bg down` / `bg up`
  - 墨迹工具：pen、eraser、selection；`selection copy` / `selection cut` / `selection paste [X,Y]`；`@1` 到 `@10000` 控制粗细/速度
- 颜色格式：颜色名、`#RRGGBB`、`#RRGGBBAA`。

【第三方】`openskydive` 文档还列出 `press`、`text`、`type`、`review`、`stop`、`box` 等命令名；本报告对未被本机错误文案直接确认的语法细节不做确定结论。

### 7.2 输入注入与光标

- CoreGraphics：`CGEvent`、`CGEventPostToPid`、`CGEventTap`、`cgEventPointerLock`、`focus_steal_preventer`。
- IOHID：`IOHIDPostEvent`、`IOHIDSystem`，失败提示 `macOS is blocking keyboard and mouse events. Allow Skydive in System Settings > Privacy & Security > Accessibility, then reconnect.`。
- Accessibility：`AXUIElement*`、`AccessibilitySupport`、`UIElementTreeTransaction`、focused UI element、selected text 拼接提示。
- 键盘布局：`TISCopyCurrentKeyboardLayoutInputSource`、`UCKeyTranslate`、`next_input_source`、`previous_input_source`。
- 光标行为：
  - `ModelCursor`、`SystemCursor`、`CursorTreatment`、`CursorSpeed`、`SkydiveCursorMotion`、`SkydiveCursorFrame`、`AngledCursorView`、`BlossomCursor`、`AgentCursorView`
  - 移动速度预设指令片段：`deliberate` / `balanced` / `fast`（说明文字见 `The Cursor speed preset at session start is ...`）
  - `allowMicrophone`、`toggleMicrophoneMute`、`virtualMouseInput`、`virtualKeyboardInput`
- 符号快捷键：`symbolicHotKeys`、`HotKey`、`focus_menu_bar`、`focus_dock`、`focus_toolbar`、`toggle_zoom`、`zoom_in`、`zoom_out`、`invert_screen`、`screenshot`、`mission_control`、`show_desktop`、`spotlight`、`application_windows`、`screenshot_region_to_clipboard` 等；未开启时提示 `Symbolic hotkeys are disabled. Enable them in Skydive Settings for the local Mac.`。

### 7.3 安全机制

【实测/包内】

- 类型：`GuardianCheck`、`GuardianDenial`、`SafetyOutcome`、`SafetyCheck`、`TransceiverGuardianTiming`、`GuardianWait`、`offersApproval`、`isGuardianApproval`、`safetyStopped`、`safetyBlocked`、`approvalFailed`。
- UI/提示：`Checking this action for safety`、`Action blocked by auto-review`、`Task stopped for safety`、`A review is pending. Click or press a key when ready, or use confirm cancel to dismiss it.`、`Send approval for this action immediately`、`Could not send approval`。
- 事件：`computer.safety.started`、`computer.safety.finished`。
- 敏感应用 bundle ID 名单出现在二进制中，覆盖密码管理器（1Password、Bitwarden、Dashlane、NordPass、Proton Pass 等）、终端（Terminal、iTerm2、Warp、kitty、WezTerm、Ghostty、Alacritty、Rio、Codex、WaveTerm 等）和浏览器（Chrome、Atlas、Comet、Brave、Edge、Opera、Vivaldi、Arc、Dia、Helium、Firefox 等）。
- 本地审批：`LocalAuthenticationRemoteService`、Touch ID 相关字符串与 `offersTouchID`。
- 安全输入焦点：`SecureInputFocus`，处理密码框/安全输入模式的按键目标和焦点恢复。
- 官方 System Card Appendix A：对所有用户同步运行两层安全系统：快速第一层检查和更慢的第二层推理监控；覆盖生物、网络安全、严重 misalignment、auto-review 和危险 computer use 动作；在被标记的响应或动作继续前介入。

### 7.4 覆盖层、标注与界面

- Metal shader：`BlossomSurface.metal`、`DockMotionBlur.metal`、`SubmittedInk.metallib`。
- Dock 视觉：`GlassDockTile`、`DockArtwork-26/27-*.plist`、`SkydiveAppIcon.icns`、`SkydiveMark.svg`。
- Composer：`GlassComposer`、`ComposerGlass`、`ComposerMenuBar`、`ComposerOverview`、`ComposerVoiceControls`、`ComposerVoiceSounds`、`LaunchDraft`、`LauncherPanel`。
- 标注/画布：`DesktopDrawing`、`DesktopDrawingNode`、`DesktopDrawingOverlay`、`DesktopCanvasWindows`、`CanvasWindow`、`InkWindow`、`InkPlatter`、`InkWriter`、`RasterInkSurface`、`DrawingLabelLayer`、`InkPreview`、`AnnotationObstacle`。
- 文件/任务笔记：`SkydiveNotesView`、`SkydiveNotesWindow`、`note_files` 表、`VFSFilePath`、`VFSPatch`、`VFSCommand`。
- 多显示器缩略图/Peek 视图：`DisplayThumbnailSource`、`ThumbnailBatch`、`ThumbnailPointer`、`thumbnailCapture`、`thumbnailSettings`。
- Onboarding：`SkydiveOnboardingView`、`OnboardingPractice`、`PracticeLedger`、`PracticeCalendar`、`OnboardingParachute`、`OnboardingPodcast`、`OnboardingExpenseForm`、`OnboardingVideoSearch`、`OnboardingInkTarget`，以及引导视频/图片资源。
- 语音音效：`VoiceSounds/start.caf`、`VoiceSounds/end.caf`，来源记录 `PROVENANCE.md` 提到 48 kHz 立体声与 24-bit PCM 处理；`DeadAir.m4a` 作为静音保活文件（用途为推断）。

## 八、持久化、录制与诊断

### 8.1 本地 SQLite

`skydive.sqlite3` 中可直接读取的表结构包括：

- `context_inputs`：`run_id`、`input_sequence`、`payload`、`client_iteration`
- `context_input_media`：`run_id`、`kind`、`input_sequence`、`decoder_start`、`audio_frames`
- `context_windows`：`run_id`、`window_id`、`recorded_at`
- `context_items`：按 run/window 存储输入条目、角色、源序号、音频序号、receipt
- `history_sessions`、`history_item_numbers`、`history_entries`、`history_tasks`、`history_typed_requests`、`history_reply_state`、`history_assistant_chunks`、`history_message_chunks`
- `task_meta`、`tasks`、`note_files`
- `video_archive_progress`

另有任务持久化/同步表，包含 `state`、`revision`、`pending`、`writer_epoch`、`tasks`（`record` BLOB）等字段；字符串中包含 `skydive.sqlite3`、`activity.sqlite3`、`skydive-recordings`。

### 8.2 记忆与任务

- 记忆/笔记 VFS 路径示例：`memory.md`、`preferences.md`、`notes.md`、`task1/notes.md`、`taskN/...`
- 设置：`skydive.permanentMemoryWords`、`skydive.notesPerTask`、`skydive.wordsPerNote`、`skydive.contextWindow`、`skydive.contextResetPercent`、`skydive.taskRetentionDays`、`skydive.startupModels`、`skydive.modelName`、`skydive.temperature`、`skydive.reasoning`、`skydive.showReasoningEffort`、`skydive.modelSpeed.*`。
- 记忆更新分片与历史附件采用 sealed/分片模型，出现 `Invalid sealed history attachment manifest.`、`The sealed history attachment does not match its manifest.`、`Expected a sealed history body.`、`ciphertext`、`last_update_id`、`chunk_count`、`chunk_index`。
- 任务恢复：应用崩溃/退出自动暂停任务；下一次连接由用户决定 resume/dismiss；同一账号限制一个活跃 Skydive 会话。

### 8.3 录制、日志与开发设置

- 录制设置：`skydive.saveVideo`、`skydive.saveVoiceAudio`、`skydive.saveSystemAudio`、`skydive.recordingRotationMinutes`、`skydive.recordingTrailingSeconds`、`skydive.videoFolder`、`skydive.saveFolder`；界面包含 `Include microphone in recordings`。
- 默认录屏目录字符串：`~/Documents/Skydive`
- 录制实现出现 `AVAssetWriter`、电影音频/视频轨道相关错误；录制分片与 trailing seconds 设置。
- 绘图诊断：`Library/Logs/Skydive/Drawing`；诊断上限 `Drawing screenshots reached their 64 MB limit.`；诊断开关 `skydive.drawingDiagnosticsEnabled`。
- 开发者/诊断界面：
  - `SkydiveWebSocketLog`、`WebSocketLogWindowController`
  - 设置：`skydive.websocketLog.raw`、`skydive.websocketLog.showCommands`、`skydive.websocketLog.showReasoning`、`skydive.websocketLog.showNotes`
  - 命令耗时与 token 统计：`Engine TTFT`、`Engine TBT`、`Connection trace budget exhausted; subsequent evidence is missing.`
  - 开发者设置：`skydive.showDeveloperSettings`、`Reset Onboarding`、`Reset Onboarding & TCC`。

## 九、远程屏幕子系统

【实测/包内】二进制中存在独立的远程屏幕/远程电脑子系统：

- 类型：`RemoteDesktopPairing`、`RemoteDesktopPeer`、`RemoteDesktopConnection`、`RemoteDesktopWindow`、`RemoteDesktopPlayback`、`RemoteComputerStore`、`RemoteComputer`、`RemoteSettings`、`RemoteEditor`、`RemoteCaptureFeed`、`RemoteMediaFragment`、`RemoteVideoSettings`。
- 协议标识：`Skydive RemoteScreen v2`、`EXPORTER-RemoteScreen-pair-v1`。
- 传输与安全：通过 Network.framework 的 `NWConnection` / TLS；出现 `Remote TLS metadata unavailable.`、`Remote TLS exporter unavailable.`、`Remote source digest unavailable.`、`Invalid remote pairing code.`、`Remote has not accepted pairing.`、`Remote pairing timed out.`。
- 远程视频：`RemoteDesktop/RemoteVideo.swift`，解析 fragmented MP4，支持 H.264/H.265 的声明与音频轨，最多一条视频轨和一条音频轨。
- 远程输入：`RemoteInputExecutor`；支持 keycode、远端键盘布局、拖动中间点；提示 `The remote accepts keyboard keycodes only and cannot type ...`、`The remote keyboard layout is not available for ...`、`For remote drags, hold the mouse button, move through intermediate waypoints, then release.`。
- 设置/文案：
  - `skydive.remotes.v1`、`skydive.selectedRemote`、`skydive.remoteQuality`、`skydive.remoteAlwaysOnTop`
  - `Mute Remote Playback`、`Unmute Remote Playback`、`Keep Remote Window on Top`
  - `Choose a remote video scale of at least 64 px that fits the model's video budget.`
  - `No default engines support the selected remote computer. Choose This Mac.`
  - `Disconnect before changing the remote.`
  - `Ink appears only in the user's remote desktop window. It is invisible in your video.`

【推断】远程屏幕子系统是 Skydive 内建的配对式远程 Mac 屏幕流/控制能力；其是否对当前账号/地区/版本开启，由设置和功能开关控制，需在 macOS 真机动态确认。

## 十、与 `@oai/sky` 的关系

| 维度 | `@oai/sky` / Codex Computer Use | Skydive |
| --- | --- | --- |
| 定位 | 窗口/桌面自动化 SDK 与插件工具 | 实时音视频桌面代理应用 |
| 入口 | `node_repl` JS `@oai/sky`，插件 `SKILL.md` | ChatGPT 应用启动 `Skydive.app`，composer/launcher |
| 通信 | 本地 helper JSON-RPC（按平台不同） | WebRTC（视频/音频/SCTP data channel）+ 本地 Unix socket（宿主设置） |
| 观察 | 按需窗口/桌面截图、UIA/AX 树 | 连续桌面视频流 + 音频流 + 事件状态 |
| 动作 | 元素/坐标点击、输入、滚动、拖动等工具调用 | 行式命令 DSL 批次 + 覆盖层/标注/任务/记忆 |
| 模型 | 通用 Codex 模型 + 工具调用 | 专为实时流式 computer use 设计的 GPT-6.1 Terra 会话 |
| macOS 组件 | `Codex Computer Use.app` / `SkyComputerUseService` | `Skydive.app` + `SkydiveHelper.app` |
| 共享部分 | `SkyPermissions`、`ComputerUseCore`、`Codex` 身份/遥测、`com.openai.sky.*` 命名空间 | 同左，但控制栈和主程序独立 |

Skydive 包内同时携带 `@oai/sky@0.8.6`，但未发现 Skydive 调用 `@oai/sky` 作为其动作执行层；Skydive 使用自己的 `DesktopControl`、`AccessibilitySupport`、`SkydiveTransceiver` 等模块。

## 十一、官方与第三方公开资料

### 11.1 官方资料

- OpenAI《Meet Skydive》（2026-12-14）：  
  `https://openai.com/index/meet-skydive/`  
  内容：macOS ChatGPT 桌面应用内置；可以看见屏幕、点击、输入和导航应用；用户可边看边反馈和改变方向；可叠加图形/标注；由 GPT-6 系列能力驱动；首发地区与套餐限制。
- OpenAI Help Center《Using Skydive on your Mac》：  
  `https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac`  
  内容：要求 macOS 26；未说完即可开始行动；后台监听计入额度；视频和音频不保留、不用于训练；取消/停止操作说明；按秒计费规则。
- GPT-6.1 Terra System Card Appendix A：  
  `https://deploymentsafety.openai.com/gpt-6-1-terra/skydive`（PDF `gpt-6-1-terra.pdf`）  
  内容：Skydive 使用 GPT-6.1 Terra；同步运行两层实时安全系统；在响应或动作执行前介入；列出安全评估、红队测试与监控召回率。

### 11.2 第三方资料与可靠性说明

- `wr-web/openskydive` 仓库 `docs/REVERSE_ENGINEERING.md`：对公开 macOS 包（版本 `26.1212.21740`，早于本文分析的 `26.1212.32238`）的独立静态分析。其组件拓扑、协议事件、媒体类型、命令 DSL 与本机复核结果基本一致，可作交叉参考。
- `wr-web/openskydive` 的 `docs/FULL_DUPLEX.md`：描述的是该项目自己的复现架构（WebSocket gateway、JPEG 帧、PCM16、Gemini Live/OpenAI Realtime adapter），不是 OpenAI Skydive 的真实实现。
- Folkbench《OpenAI Skydive Architecture Deep Dive》（2026-12-15）：  
  `https://folkbench.com/en/research/openai-skydive-realtime-cua-architecture`  
  提出“200 ms micro-turn / 5 Hz”“1D causal LM with causal masks”“三种全双工 Transformer 路线”等说法。这些属于第三方基于公开行为和论文的架构推测，当前客户端分发包中无法验证，应作为模型侧假说记录。
- 其他媒体报道（VentureBeat、TechCrunch、The Verge 等）：提供“continuous live video + raw mic audio”“17x/26x faster”等产品级描述，与官方发布文一致，但未提供客户端协议细节。

## 十二、尚未验证的部分与后续方向

当前无法从 macOS 客户端静态分析确认的内容：

1. 服务端模型内部调度：是否固定 200 ms micro-turn、视频/音频 token 的注入方式、语音与命令 token 的协同生成策略。
2. 信令服务器的具体 HTTP 方法、请求体字段、预留 WebRTC 通道的完整格式（当前只确认 URL、协议标识和预留/回退字符串）。
3. 实时包时序：实际视频帧率、码率、Opus 帧长、关键帧间隔、data channel 事件频率和延迟分布。
4. 远程屏幕子系统的配对发现机制、TLS 证书校验细节以及功能开关的实际开启范围。
5. 安全审查第一层/第二层的具体模型与超时阈值（System Card 只给出机制和统计指标）。

后续动态验证建议：

- 在 macOS 26 真机上安装 ChatGPT 26.1212.32238，登录有 Skydive 权限的账号。
- 通过系统代理/HTTP 调试工具记录信令请求、SDP offer/answer 和 `session.created` 时序。
- 打开 Skydive 内置 WebSocket/Connection Log 与开发者设置，观察事件类型、命令批次频率和重连恢复流程。
- 使用真实桌面操作记录上行媒体参数和物理输入抢占的时延分布。

## 十三、复现分析步骤

```bash
# 下载官方 macOS arm64 包
curl -L -o ChatGPT-darwin-arm64-26.1212.32238.zip \
  https://persistent.oaistatic.com/codex-app-prod/ChatGPT-darwin-arm64-26.1212.32238.zip

# 校验 SHA-256
sha256sum ChatGPT-darwin-arm64-26.1212.32238.zip
# 预期：54780ce75b1cd2ed86891b67bcb59ca0351122580beea4dc45ab193c3c5fd6c8

# 解包后主要分析路径
ChatGPT.app/Contents/Resources/Skydive.app/Contents/MacOS/Skydive
ChatGPT.app/Contents/Resources/Skydive.app/Contents/SharedSupport/SkydiveHelper.app/Contents/MacOS/SkydiveHelper
ChatGPT.app/Contents/Resources/Skydive.app/Contents/Frameworks/LiveKitWebRTC.framework/Versions/A/LiveKitWebRTC
ChatGPT.app/Contents/Resources/app.asar
ChatGPT.app/Contents/Resources/webview.asar
ChatGPT.app/Contents/Resources/cua_node/lib/node_modules/@oai/sky
```

常用静态分析命令：

```bash
strings -n 6 Skydive | less
grep -aoE 'https?://[^"[:space:]]+' Skydive | sort -u
python - <<'PY'
import re
data = open('Skydive', 'rb').read()
for m in re.finditer(rb'CREATE TABLE[\s\S]{0,1800}?\);', data):
    print(m.group(0).decode('utf-8', 'replace'))
PY
```

## 十四、对 luna-cua 的直接启示

Skydive 的能力来自模型、客户端、服务端和训练数据的联合设计。对 luna-cua 的参考价值集中在可迁移的 harness 机制：

- 观察与动作绑定：每次点击/输入绑定到具体窗口与观察视图，动作后读回结果；过期视图失效。
- 结果三态与不盲目重放：`possibly_sent` 先读回业务状态，禁止自动重发；对应 Skydive 的“Earlier commands may already have taken effect”。
- 输入抢占与释放：取消时释放按住键鼠，停止后续命令，保留可恢复状态。
- 紧凑的动作与结果协议：上下文压缩、稳定错误文案、明确的前置条件。
- 可选的安全审查与审批层：宿主策略、敏感应用保护、用户确认流程。
- 任务/记忆持久化放在宿主层，避免与模型实现强绑定。

Skydive 的实时视频/音频流、WebRTC 双工、低层命令 DSL 与自研模型强耦合，直接复刻不能为通用大模型提供可靠的 computer use；luna-cua 继续走“模型无关 SDK + 结构化观察/动作契约 + 可靠运行时”的路线，复用其中的可靠性、抢占、回执和安全思路即可。
