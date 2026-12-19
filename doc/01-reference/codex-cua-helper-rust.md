# Rust helper 行为规格（`codex-computer-use.exe` 0.8.8）

分析样本：`@oai/sky@0.8.8/bin/windows/codex-computer-use.exe`（`1,588,016` 字节，SHA-256 `3636d035ccd09b4d17b30a03553f0ba9a16724161f9b27e8f330b7de536772b6`）。

方法：PE 段表 / `.pdata` 函数边界 / 导入表 + capstone 定向反汇编 + `.rdata` 长度前缀字符串恢复。本文只把当前二进制可验证或直接推出的内容作为事实；推断与未决单独标注。相对 0.8.6，0.8.8 的可见字符串集合一致（仅 Authenticode 证书链从 CA 03 更新为 CA 04），`.pdata` 函数数由 2903 变为 2905，`.text` 由 `0x12d840` 变为 `0x12d8c0`；行为规格已在 0.8.8 上复核。

## 一、二进制与依赖

| 项 | 值 |
| --- | --- |
| 架构 | PE32+ x86-64，Windows CUI 子系统 |
| Rust | `rustc 58cf8f9c35b355199727627d07ae34a4e2846d67` |
| `.text` | `0x12d8c0` 字节 |
| 函数边界 | `.pdata` 共 2905 个函数 |
| `windows` crate | `0.61.3`（`windows-core 0.61.2`、`windows-strings 0.4.2`） |
| 其他可见依赖 | `serde_json 1.0.149`、`serde_core 1.0.228`、`base64 0.22.1`、`anyhow 1.0.102`、`indexmap 2.14.0`、`toml 0.8.23`、`toml_edit 0.22.27`、`toml_write 0.1.2`、`winnow 0.7.15`、`hashbrown 0.17.1`、`itoa 1.0.18` 等 |
| 编译机路径 | `C:\Users\runneradmin\.cargo\registry\src\openai.firewall.socket.dev-09143817edd8987b\...` |

无符号表；UIA、WGC、D3D11、D2D、Windows.UI.Composition、WinHTTP/Auth、音频回环全部直接调用 Windows crate 的原始 COM/Win32 接口，没有封装框架。

自有源码文件名（从 panic / 路径字符串读到）：

```text
src/app.rs
src/audio.rs
src/accessibility.rs
src/accessibility/monitor.rs
src/capture/async_wait.rs
src/capture/completion.rs
src/capture/image.rs
src/capture/session.rs
src/capture/worker.rs
src/codex/notify_config.rs
src/dpi.rs
src/env.rs
src/input/initial_cursor.rs
src/input/interruption.rs
src/overlay/mod.rs
src/overlay/color.rs
src/overlay/cursor/motion.rs
src/policy/auth.rs
src/policy/managed.rs
src/policy/url_policy.rs
src/shell/app_catalog.rs
src/shell/app_identity/native.rs
src/shell/process.rs
src/shell/registry.rs
```

## 二、进程入口、CLI 与配置

### 1. 启动参数

`src/app.rs` / `src/env.rs` 解析：

```text
--parent-pid <pid>            父进程存活监视
--system-cursor-manager       同一 exe 的隐藏子模式
--previous-notify <json>      宿主写入 notify 配置时保留旧通知
```

- `--parent-pid`：父进程句柄终止后退出，防止 helper 成为孤儿；
- `notify_config.rs`：宿主用 `codex-computer-use.exe turn-ended --previous-notify <json>` 管理 `config.toml` 的 `notify`，让 CLI/app-server 在 turn 结束时通知 helper；
- 环境变量：`CODEX_CLI_PATH`、`SKY_ENABLE_AUDIO`、`SKY_WINDOWS_HOST_EXE`、`OAI_SKY_WINDOWS_BIN`、`OAI_SKY_WINDOWS_API`、`SKY_CUA_NATIVE_PIPE*` 等（由 JS/宿主侧读取或透传）；
- `notify` 相关错误：`missing value for --previous-notify`、`missing turn-ended payload`、`invalid arguments`、`resolve Windows Computer Use executable path`。

### 2. 隐藏参数与单例

- `--system-cursor-manager`：由 helper 自身以子进程重启，独占系统光标修改；
- `CodexComputerUseCursorOverlay` 窗口类 + 命名互斥锁 `active cursor overlay was already released` / `create cursor overlay singleton mutex`；
- `Local\CodexComputerUseSystemCursorManager-<pid>-*` 系列命名事件；
- `Local\CodexComputerUseTurnEnded-<...>` 事件（turn 结束通知）。

## 三、Codex App-Server 身份与策略

helper 启动后会启动本地 `codex app-server` 子进程（路径来自 `CODEX_CLI_PATH` 解析），使用 JSON-RPC：

```text
clientInfo: {
  name: "codex-computer-use",
  title: "Windows Computer Use Helper",
  version: "0.1.0",
  capabilities: { experimentalApi: true, optOutNotificationMethods: [...] },
}
initialize
getAuthStatus { includeToken, refreshToken }
configRequirements/read { includeLayers }
config/read
```

证据字符串：`failed to launch codex app-server`、`failed waiting for codex app-server`、`codex app-server exited without a result`、`failed to parse app-server JSON-RPC response`、`did not return requirements`、`did not return config`、`https://api.openai.com/auth`、`chatgpt_account_id`、`src\policy\auth.rs`、`src\policy\managed.rs`。

### 1. 策略数据结构

从 serde 结构体字段串还原：

```text
PolicySource {
  feature_status,
  featureRequirements/features...
}
PolicyFeatures {
  computerUse / computer_use,
  allow_persistent_approval,
  ...
}
AppRules {
  allowBrowserAndComputerUse / allow_browser_and_computer_use,
  defaultAppAccess / default_app_access,
  aumids: { allow, deny },
  exes: [...]
}
WindowsRules { allow, deny }
ExeRule {
  publisherName / publisher_name,
  productName / product_name,
  binaryName / binary_name,
  access,
}
```

策略判定输出：

- `Computer Use is disabled by policy`
- `Computer Use is not allowed on this app by policy`
- `policy requires a registered packaged app` / `policy requires a resolved executable path` / `policy requires an absolute executable path`
- `app catalog identity changed before launch`
- `app package is not in a valid state` / `app package is not signed` / `registered app identity does not match the launch target`

### 2. 应用审批（新增于当前版本）

当策略要求审批时，helper 不直接执行，结果返回：

```json
{
  "ok": false,
  "approvalRequest": {
    "app": "<identifier>",
    "displayName": "<name>",
    "riskLevel": "low" | "high",
    "allowPersistentApproval": true | false
  }
}
```

证据字符串：`AppApprovalRequest`、`riskLevel`、`allowPersistentApproval`、`Computer Use requires approval to use `、`computer-audio` 特殊审批对象、`resolved app is missing an approval subject`。

JS `helper_transport.js` 逻辑：

1. 解析 `approvalRequest`，app 必须是非空字符串；`riskLevel` 只接受 `low|high`；
2. 调 `createElicitation` 或宿主 `requestComputerUseApproval` 弹窗：
   - 普通 app：`Allow Codex to use <displayName>?`
   - 音频：`Allow Computer Use to record computer audio?`
   - meta 包含 `codex_approval_kind: "mcp_tool_call"`、`connector_id: "computer-use"`、`persist: ["session","always"]` 或 `["session"]`、`riskLevel`、`tool_params: {app}`；
3. 用户拒绝抛 `Computer Use was not approved to use <displayName>`；
4. 用户选择 `always` 但 `allowPersistentApproval=false` 时仍拒绝；
5. 批准后重发同一请求，元数据增加 `x-oai-cua-approved-app: <app>`。

### 3. 浏览器 URL 策略（`src\policy\url_policy.rs`）

当前 helper 对浏览器目标强制 URL 策略。字符串：

```text
Computer Use has been stopped for this turn because it is not allowed on the current browser URL.
Stop your work and send a final message noting why Computer Use ended.
Note that Computer Use is not allowed on this URL even if the user navigates to it themselves.
Computer Use has been stopped for this turn because it could not verify whether the current browser URL is allowed.
Computer Use has been stopped for this turn because browser URL policy enforcement is not yet supported for the current Windows browser.
```

可识别的浏览器名单串：`msedge chrome brave opera iexplore firefox dia`（并出现类似 `msedgechromebraveoperaiexplorefirefoxbrowserdia` 的拼接，是长度前缀表的相邻表现）。无法读取 URL 的浏览器直接返回“尚未支持 URL 策略”停止状态；被拒绝 URL 在 turn 内粘滞停止，即使随后导航也不恢复。URL 规则结构由 `PolicySource` 下发的 allowed/denied 列表和 host 通配组成（与 `browser-desktop` 的 URL policy 同源规则，实现在 helper 内独立复刻）。

## 四、Windows 导入表与输入通道

`objdump -p` 的主要导入：

```text
user32.dll: SendInput, keybd_event, SetCursorPos, SetForegroundWindow,
            SetActiveWindow, SetFocus, AttachThreadInput, SwitchToThisWindow,
            ShowWindow, WaitForInputIdle, BringWindowToTop, SetWindowPos,
            OpenInputDesktop, GetMonitorInfoW, WindowFromPoint, GetDpiForWindow,
            SetSystemCursor, CreateCursor, DestroyCursor, CreateWindowExW,
            SetLayeredWindowAttributes, SetWindowDisplayAffinity, SetWindowsHookExW...
uiautomationcore.dll: UIAutomation COM 接口
d3d11.dll / d2d1.dll / dwrite.dll / dwmapi.dll: 覆盖层与 WGC 转换
windowsapp / WinRT: Graphics.Capture, Imaging, Storage.Streams, UI.Composition
wintrust.dll / crypt32.dll / version.dll: 可执行文件身份签名校验
winhttp.dll / ole32.dll / shell32.dll / propsys.dll / dwmapi.dll
```

**不存在**：`PostMessageW`、`SendMessageW`、`PrintWindow`、`BitBlt`、`GetDC`、`BlockInput`、`MapVirtualKey`。输入只有 `SendInput`/`keybd_event` 路径（`SendInput` 是主要路径），没有消息注入或静态截图。

`OpenInputDesktop` / `GetUserObjectInformationW` + 字符串 `Windows desktop is locked` 用于锁屏检查；锁屏时直接拒绝并提示解锁。

## 五、协议方法、参数与响应

### 1. 请求 / 响应结构

`Request { id, method, params, meta }`；`meta` 包含：

- `session_id`, `turn_id`, `thread_id`, `call_id`, `model`, `reasoning_effort` 等 turn 元数据；
- `x-oai-cua-request-budget-ms`：请求预算；
- `x-oai-cua-approved-app`：审批后重发时的 app 标识。

响应三选一：

```json
{"id": 1, "ok": true, "result": ...}
{"id": 1, "ok": false, "approvalRequest": {...}}
{"id": 1, "ok": false, "error": "..."}
```

未知方法：`unsupported method: <name>`。

### 2. 方法全集（Rust window2 + 辅助）

```text
list_apps  list_windows  get_window  launch_app  get_window_state
click_element  scroll_element  click  drag  scroll  press_key  type_text
set_value  perform_secondary_action  activate_window
start_audio_recording  stop_audio_recording
diagnostic_state  close  end_turn
```

参数结构（serde 结构体清单）：

```text
WindowApiWindow { app, id, title? }
WindowParams { window }
WindowLookupParams { app?, id }
LaunchAppParams { app }
GetWindowStateParams { window, include_text, include_screenshot }
ClickParams { window, x, y, screenshotId?, click_count, mouse_button }
ElementClickParams { window, element_index, click_count, mouse_button }
ScrollParams { window, x, y, screenshotId?, scrollX, scrollY }
ElementScrollParams { window, element_index, direction, pages }
DragParams { window, from_x, from_y, to_x, to_y, screenshotId? }
PressKeyParams { window, key }
TypeTextParams { window, text }
SetValueParams { window, element_index, value }
PerformSecondaryActionParams { window, element_index, action }
StartAudioRecordingParams { max_duration_ms }
EmptyParams {}
```

校验错误示例：

- `window.app is required`
- `window id out of range: <n>`
- `right double click is not supported`
- `get_window_state must request include_text, include_screenshot, or both`
- `max_duration_ms must be from 100 through 300000`（源码为格式化字符串）
- `computer-use request budget exhausted`

## 六、UI Automation 与窗口枚举

### 1. 窗口过滤

顶层噪声黑名单：

```text
Default / IME / MSCTFIME UI / Program Manager / Taskbar /
Backstop Window / Input Occlusion Window
Windows.UI.Core.CoreWindow / Windows.UI.Core.AppWindow
```

进程排除：`LockApp.exe`、`ApplicationFrameHost.exe`、`_proxy.exe`。UWP 应用通过 `EnumChildWindows` 查找真正的子内容窗口（`no packaged app child window found`）。

### 2. 应用分类词典

二进制内嵌按用途分组的名称表（用于策略/风险分类与列表排序）：

- 终端类：`alacritty bash cmd cmder conemu conemu64 conemu64c conemuc conhost fluentterminal git-bash hyper kitty mintty mobaxterm openconsole powershell powershell_ise putty puttytel pwsh tabby terminal terminus termius ttermpro warp wezterm wezterm-gui windowsterminal wsl wt`
- 密码管理器类：`1password 1password-browsersupport bitwarden dashlane enpass ... icloudpasswords identities keepass ... lastpass nordpass proton pass protonpass roboform`
- 安全软件类：AVG、Avast、Bitdefender、CrowdStrike、Kaspersky、McAfee、Microsoft Defender、Norton、Sophos 等百余项
- 浏览器类：`msedge chrome brave opera iexplore firefox dia`（URL 策略）
- 排除名单还包含 `codex` / `chatgpt` 等自身相关进程（见字符串表）

### 3. 应用目录与身份校验

采集来源：

```text
shell:AppsFolder\
Start Menu Programs（用户/机器）
%LOCALAPPDATA%\Microsoft\WindowsApps
HK* App Paths / Uninstall / UserAssist
AppModel Repository / AppxAllUserStore
```

缓存：`computer-use-app-catalog\shell-apps.json`，结构：

```text
ShellAppsCache { apps: [ShellApp], cached_at_unix_seconds }
ShellApp { display_name, identifier, target_path, process_keys,
           last_used, use_count, install_state }
```

内置映射（Paint/SnippingTool/Calculator/Terminal）用于快速识别打包应用。`launch_app` 前使用：

```text
WinVerifyTrust
GetFileVersionInfoExW / VerQueryValueW
CertNameToStrW
SHCreateItemFromParsingName
```

进行 Authenticode 签名、发布者、版本资源、签名唯一性校验（错误：`executable has no unambiguous signer`、`executable publisher is missing`、`executable signature is not trusted (<publisher>)` 等），再结合 app-server 策略解析出绝对可执行路径，防止同名替换。

## 七、UIA 树格式与压缩（定向反汇编验证）

当前二进制中，引用树截断字面量的函数为：

- 遍历器：RVA `0x1c800`–`0x1e8e9`，长度 8425 B；
- 节点格式化器：RVA `0x1f571`–`0x1fcf6`，长度 1925 B。

验证到的立即数：

- 深度上限 `cmp qword [rsp+0x58], 0xc7`（199），超过写截断原因 `max_depth`；
- 子节点提取上限 `cmp r12d, 0x65`（101），超过写 `child_limit`；
- 折叠阈值 `cmp r12d, 0x1f3`（499），超过后记 omitted 子节点；
- 循环保护写截断原因 `cycle`。

节点行输出由格式化器拼装，可见字段标签与文本：

```text
Role
(disabled)
(collapsed) / (expanded) / (partially expanded)
(settable) / (settable, string) / (settable, float)
Value: <v>
Description: <v>
Secondary Actions: <a, b>
ID: <AutomationId>          ; 含下划线的 AutomationId 被过滤
(truncated: <n>, omitted <m> children)
Focused element: ...
Selected text: ...
Selected elements: ...
Document text: ...
```

渲染规则：

- 先序遍历，根节点从深度 0 开始；
- 深度 >199 停止；提取子节点超过 101 截断；总数超过 499 折叠；
- 单子/无意义容器提升、同类 role 链扁平化、相邻文本合并；
- 带 `selected` / `focused` / `expanded` 等状态标记；
- 每个节点显示从 1 开始的稳定元素索引，供 `element_index` 使用。

树索引只在一次 state 观察内有效；滚动后同一 RuntimeId 可能映射到新数据行，模型必须重新观察。

### 元素校验与点击路径

UIA 元素注册表按 observation 缓存 UIA 元素、RuntimeId、目标进程、父节点与 BoundingRectangle。`click_element` 路径：

```text
element_index → 元素记录
  → 校验 runtime ID / 进程 / 父节点
  → 校验 BoundingRectangle 与缓存 bounds
  → WindowFromPoint 校验点击坐标仍落在目标窗口
  → SendInput 注入真实鼠标点击
```

错误文案：`no longer matches the cached runtime ID`、`no longer belongs to the cached target process`、`element no longer exposes ScrollPattern`、`element no longer exposes ExpandCollapsePattern`、`has no cached bounds`。

`set_value` 是唯一纯 UIA 动作：`ValuePattern.SetValue` / `RangeValuePattern.SetValue`，校验只读状态与是否 settable（`Cannot set a value for an element that is not settable`、`focus element before setting value`）。

### 3. UIA 线程模型

- 独立 accessibility worker 线程执行 COM UIA 查询；
- 缓存锁：`accessibility cache lock`、`accessibility cache revision lock`、`accessibility window-opened lock`；
- 目标元素操作通过 monitor 线程做元素定位/等待；
- 超时/失效返回结构化错误，不把旧元素静默重试。

## 八、截图与帧缓存

WGC 管线：

```text
EnumWindows / DwmGetWindowAttribute 获取窗口与可见边界
  → MonitorFromWindow + GetMonitorInfoW
  → IGraphicsCaptureItemInterop.CreateForMonitor
  → Direct3D11CaptureFramePool.CreateFreeThreaded
  → CreateCaptureSession / StartCapture / FrameArrived
  → 裁剪到窗口区域
  → Windows.Graphics.Imaging SoftwareBitmap / BitmapEncoder(jpeg, ImageQuality)
  → InMemoryRandomAccessStream → DataReader → base64 data URL
```

相关错误：`capture item has invalid size`、`CreateCaptureSession failed`、`SetIsCursorCaptureEnabled failed`、`FrameArrived timed out`、`window crop is outside captured monitor`、`capture conversion did not complete`、`previous capture conversion is still completing`。

缓存：`capture cached session` / `computer-use cached capture session failed` / `lastCaptureInvalidationReason` / `FrameArrived timed out`；尺寸变化时重建 FramePool，失败则丢弃整个 capture session 重新构造。截图返回多个区域（window 区域及附加 UI），带 `id`、`zIndex`、`originX/Y`、`width/height`、`url`，客户端逐个 emit。

观察失效校验：

```text
read current window bounds before input
window bounds changed before coordinate input
window changed before coordinate input
window id no longer resolves to the requested coordinate input target
coordinate input target is unavailable
window bounds changed; take a fresh window state before retrying
```

## 九、输入、键名与剪贴板

### 1. 坐标与焦点

- 坐标输入前读取当前窗口 bounds 并缓存；bounds 变化拒绝旧坐标；
- 坐标越界报 `(<x>, <y>) is outside viewport ...` / `outside window bounds ...`；
- 坐标命中的窗口不等于目标，报 `(<x>, <y>) is over <app>, not target window <app>`；
- 输入前自动激活目标窗口（`SetForegroundWindow` / `SwitchToThisWindow` / `AttachThreadInput` / `WaitForInputIdle` / `ShowWindow`）；
- `focus_steal_preventer` 与最小化恢复保护存在（`ShowWindow(SW_RESTORE)` 后校验前台）。

### 2. 键名表

键名归一化在 helper 内完成；JS 只按 `+` 拆分并 trim。别名表证据（拼接字符串）：

```text
CONTROL CTRL CTRL_L CONTROL_L CTRL_R CONTROL_R
SHIFT SHIFT_L SHIFT_R
ALT OPTION ALT_L OPTION_L ALT_R OPTION_R
WIN WINDOWS META COMMAND CMD SUPER OS ...
ENTER RETURN KP_ENTER NUMPAD_ENTER ...
TAB CLEAR SPACE ESC ESCAPE BACKSPACE DELETE DEL INSERT HOME END ...
UP DOWN LEFT RIGHT ...
F1..F20
KP_0..KP_9 及多种 numpad 别名
PLUS EQUAL MINUS HYPHEN COMMA PERIOD SLASH ...
```

错误：`unsupported key: <name>`、`key is required`。

### 3. 文本与剪贴板

- `type_text` 走 `SendInput` + `KEYEVENTF_UNICODE`（UTF-16 码点）；
- 剪贴板写后读回校验（`OpenClipboard` / `EmptyClipboard` / `GlobalAlloc` / `SetClipboardData` / `GetClipboardData`），错误 `verify clipboard text before paste`、`clipboard did not contain requested text after setting it`，校验通过后发 `CTRLV`；该路径由 helper 内部文本/粘贴辅助逻辑使用，window2 JS 协议没有独立 `paste` 方法。

### 4. 物理输入抢占与中断

`src\input\interruption.rs`：

- `SetWindowsHookExW` 安装键盘/鼠标低级钩子，错误 `failed to install keyboard hook` / `failed to install mouse hook`；
- 用户真实输入与代理注入通过标志区分；检测到用户输入后：
  - 停止/取消当前动作；
  - 返回 `WindowsInputInterruption` / `user input was detected in this window; call get_window_state before continuing`；
  - 后续动作要求先重新观察；
- 物理 Escape：`computer-use-escape-stop`、`UserInterruptionMonitor`、`UserInterruptionEvent`；
- turn 结束：`signal computer-use turn-ended event`、`Local\CodexComputerUseTurnEnded-...`、`Computer Use is no longer available in this turn because the turn has ended...`；
- 中断标记文件：`%CODEX_HOME%/cache/computer-use/interrupts/<conversation>/<turn>/`，目录/写入错误有独立文案；
- 退出码 130 被 JS 传输层识别为物理 Escape 停止。

## 十、音频回环录制（`src\audio.rs`）

- `start_audio_recording { max_duration_ms }`：100–300000ms，默认 60000；
- 后台线程通过 COM 创建设备枚举器，取默认音频输出端点，激活 loopback 捕获流；
- 采集 PCM 转换为 24kHz stereo WAV（`RIFF WAVE fmt data` 头由 helper 写入临时路径，返回 `filepath`、`data_url`）；
- 同一时刻一个录制；停止方法返回完整音频；超时/调用者停止有错误路径；
- 字符串：`initialize computer audio capture`、`open computer audio capture stream`、`start computer audio capture`、`read computer audio packet`、`write captured computer audio`、`captured computer audio is too large`、`convert computer audio filepath`；
- 音频受 JS 层模型 allowlist 与宿主 `computerAudio` 功能双重门控。

## 十一、覆盖层与系统光标管理器

详见 [codex-cua-overlay.md](codex-cua-overlay.md)。当前版本确认：

- D3D11 + Direct2D + `Windows.UI.Composition` 渲染光标/状态条/边缘呼吸/流光；
- 独立 `--system-cursor-manager` 子进程隐藏系统光标并通过命名事件握手：
  `suppress` / `restore` / `shutdown` / `ready` / `ack`；
- 父进程退出或显示器配置变化时恢复/重新抑制系统光标；
- 截图时 `exclude display overlay from captures`，覆盖层不污染目标画面；
- 覆盖层渲染设备丢失后销毁重建并重试当前渲染（`recreate cursor overlay after ...`）。

## 十二、会话预算、诊断与关闭

- 请求 `meta` 携带 `x-oai-cua-request-budget-ms`（JS 传超时毫秒数）；helper 内计时，超时返回 `computer-use request budget exhausted`；
- `diagnostic_state` 返回字段：

```text
app, title, windows, screenshots, accessibility,
cacheDiagnostics: {
  zIndex, url, originX, originY, width, height, appId, processId,
  rootHwnd, inputHwnd, processName, bounds,
  snapshotRevision, accessibilityRevision, accessibilitySnapshotCount,
  captureCachedSessionCount, lastCaptureInvalidationReason
}
```

- `close` / `end_turn`：释放本回合按键、拖动、光标动画、捕获资源与覆盖层；
- `SessionCacheEnvelope { session_id, turn_id }` 作为会话缓存与预算作用域。

## 十三、关键错误文案与恢复

| 场景 | 错误/恢复指令 |
| --- | --- |
| 旧窗口/旧坐标 | `call get_window_state before using this window`、`window changed; call get_window_state before retrying` |
| 元素失效 | `Accessibility element ... is stale or missing`（Swift/浏览器）或 Rust 的 `...no longer matches the cached runtime ID` |
| 点错窗口 | `(<x>,<y>) is over <app>, not target window <app>` → 重新激活/截图 |
| 锁屏 | `Windows desktop is locked` → 请用户解锁 |
| 用户输入 | `user input was detected...` / `WindowsInputInterruption` → 重新观察 |
| Escape 停止 | `Computer Use was stopped by the user with the physical Escape key...` |
| 预算耗尽 | `computer-use request budget exhausted` |
| 审批 | `Computer Use requires approval to use ...` / `Computer Use was not approved to use ...` |
| URL 策略 | 对应浏览器 URL 的停止文案，turn 内不可继续 |
| 音频 | `max_duration_ms must be from 100 through 300000` / `computer audio packet has no data` |

## 十四、未决与重建注意

1. 二进制没有 `desktop_close` / `desktop_cancel` 协议字面量，但 JS 全桌面客户端会发送它们；分派入口未完全定位。
2. UIA 元素缓存失效、CaptureSession 缓存失效的部分触发点可确认行为，但 `lastCaptureInvalidationReason` 的全部写入点未完全定位。
3. App-server 策略响应里各允许规则的完整优先级只按字段名与错误分支还原，未做真实账号动态验证。
4. 音频采集使用的 COM vtable 由系统接口动态解析，没有对应可读接口名导入；已确认默认输出、loopback、24kHz stereo WAV 行为，重采样质量细节未验证。
5. Rust helper 无源码工程与 PDB；本文的“源码”是行为规格与结构还原，不是原始工程文件。

## 十五、原工程目录级可读源码重建

已按原二进制保留的 `src/.../*.rs` 路径重建 32 个 Rust 源文件（约 4700 行），输出到 `tmp/codex-cu/reconstructed-src/rust-helper/`（行为规格按 0.8.8 复核，源码重建基线为 0.8.6/0.8.8 共有的协议与行为）：

- `README.md`：还原方式、证据等级、目录结构、已还原行为与未决点；
- `EVIDENCE.md`：关键字对应的字符串 RVA 与引用函数 RVA 表；
- `Cargo.toml` + `src/`：`app.rs`、`env.rs`、`dpi.rs`、`audio.rs`、`accessibility.rs`、`accessibility/monitor.rs`、`capture/{async_wait,completion,image,session,worker}.rs`、`codex/notify_config.rs`、`input/{initial_cursor,interruption}.rs`、`overlay/{color,cursor/motion}.rs`、`policy/{auth,managed,url_policy}.rs`、`shell/{app_catalog,process,registry,app_identity/native}.rs`。

文件头逐模块标注 `[确证]`、`[反汇编]`、`[推断]` 证据；所有文件已通过 `rustfmt` 解析检查。该目录是原工程目录结构的可读等价源码，不是原始工程逐字文本。
